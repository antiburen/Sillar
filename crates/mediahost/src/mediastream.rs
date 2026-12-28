//! Descarga progresiva de un medio: peticiones de rango al cliente de red del navegador y
//! entrega al proceso de medios, solo hasta donde este pide.
//!
//! Con la ventana llena la descarga se queda parada y la propia conexion frena al servidor.
//! Si se corta, sigue por donde iba.
//!
//! Un reproductor de Media Source Extensions no descarga nada: [`run_mse`] le pasa lo que la
//! pagina anade a sus `SourceBuffer`, ya demultiplexado por el renderer.

use super::media::{Inner, Player, Process, Want, lock};
use sillar_media::mime::Container;
use sillar_media::shared::{CONTROL_LEN, ring_len};
use sillar_mediaproc::media::Shm;
use sillar_net::{Client, Event, Fetch, Request};
use sillar_protocol::media::{MAX_MEDIA_CHUNK, ToMedia};
use sillar_protocol::{DocumentId, MediaEvent, MseOp, PageId};
use sillar_sys::ipc::{IpcError, SharedAccess, SharedHandle, SharedMemory};
use sillar_sys::sandbox::{MediaProfile, SandboxedProcess};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Tramas del anillo de audio (algo mas de un segundo a 48 kHz).
const RING_FRAMES: usize = 1 << 16;
/// Reintentos seguidos de la descarga sin avanzar.
const MAX_RETRIES: u32 = 3;
/// Descargas que puede reiniciar un reproductor: un proceso comprometido no debe poder usarlo
/// para machacar a un servidor.
const MAX_RESTARTS: u32 = 5_000;

/// Codigo de `MediaError` y causa.
pub(crate) type Failure = (u8, String);

enum Step {
    Data,
    /// Nada por ahora.
    Wait,
    End,
    Broken,
}

/// Por donde salen las peticiones de un reproductor.
pub enum Source {
    Net(Client),
    /// Con service workers, se piden al hilo principal, que sabe quien las responde.
    Asked(Box<dyn Fn(Request) -> Receiver<Fetch> + Send>),
    /// Un `Blob` del documento (o una URL `data:`), que llega aparte (`MediaHub::blob`).
    Blob,
}

impl Source {
    /// `None`: el reproductor se cerro mientras esperaba.
    fn fetch(&self, p: &Player, request: Request) -> Option<Fetch> {
        let reply = match self {
            Source::Net(client) => return Some(client.fetch(request)),
            Source::Asked(ask) => ask(request),
            Source::Blob => return p.blob.fetch(|| p.closed(), &request),
        };
        while !p.closed() {
            match reply.recv_timeout(Duration::from_millis(100)) {
                Ok(fetch) => return Some(fetch),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        None
    }
}

/// Con la descarga suspendida este rato y sin reproducir, se suelta la conexion: son pocas por
/// servidor y otras cargas (otros medios, imagenes, `fetch`) la esperan.
const RELEASE_AFTER: Duration = Duration::from_secs(2);

struct Download<'a> {
    source: &'a Source,
    request: &'a Request,
    fetch: Option<Fetch>,
    /// Proximo byte que se entregara.
    pos: u64,
    /// Bytes recibidos que aun no se han entregado.
    rest: Vec<u8>,
    /// Bytes que hay que descartar: el servidor no atiende rangos y se empezo de cero.
    skip: u64,
    ranges: bool,
    validator: Option<String>,
    /// URL final de la primera respuesta (tras sus redirecciones): los rangos van solo a ella.
    final_url: Option<sillar_url::Url>,
}

struct Head {
    total: Option<u64>,
    content_type: String,
}

impl Download<'_> {
    /// Empieza en `offset` y espera la cabecera.
    fn start(&mut self, p: &Player, offset: u64) -> Result<Head, Failure> {
        self.rest.clear();
        self.fetch = None;
        let from = if self.ranges { offset } else { 0 };
        let validator = self.validator.as_deref().filter(|_| from > 0);
        let mut req = self.request.clone();
        if let Some(u) = &self.final_url {
            // Los rangos siguientes, a la URL que se olfateo y sin redirecciones (ORB).
            req.url = u.clone();
            req.redirect = sillar_net::RedirectMode::Error;
        }
        let Some(mut fetch) = self.source.fetch(p, req.with_range(from, None, validator)) else { return Err((2, String::new())) };
        // Antes de tener nada, un fallo es que la fuente no sirve; despues, que fallo la red.
        let code = if self.validator.is_none() && offset == 0 { 4 } else { 2 };
        let head = loop {
            if p.closed() {
                return Err((2, String::new()));
            }
            match fetch.recv_timeout(Duration::from_millis(100)) {
                Err(()) | Ok(Some(Event::Progress { .. })) => {}
                Ok(Some(Event::Head(h))) => break h,
                Ok(Some(Event::Error(e))) => return Err((code, e.to_string())),
                _ => return Err((code, "respuesta vacia".into())),
            }
        };
        if !(200..300).contains(&head.status) {
            return Err((code, format!("estado {}", head.status)));
        }
        // Opaca: algun salto fue a otro origen sin CORS (comparado con el origen real del
        // documento, opaco incluido). La primera respuesta lo fija y se dice a la pagina antes
        // que ningun fotograma; si un rango posterior cambia, se corta: mezclaria pixeles.
        let opaque = matches!(head.response_type, sillar_net::ResponseType::Opaque | sillar_net::ResponseType::OpaqueRedirect);
        {
            let mut known = lock(&p.opaque);
            match *known {
                None => {
                    *known = Some(opaque);
                    p.tell(MediaEvent::Origin { opaque });
                }
                Some(o) if o != opaque => return Err((2, "la respuesta cambio de origen".into())),
                Some(_) => {}
            }
        }
        // Los documentos opacos que nunca se entregan a una pagina tampoco se decodifican.
        if sillar_net::orb::withheld(&head) {
            return Err((4, "respuesta bloqueada".into()));
        }
        let later = self.final_url.is_some();
        if *self.final_url.get_or_insert_with(|| head.url.clone()) != head.url {
            return Err((2, "la respuesta cambio de URL".into()));
        }
        let got = head.headers.get("etag").filter(|e| !e.trim_start().starts_with("W/")).or_else(|| head.headers.get("last-modified"));
        if head.content_range().is_some() && from > 0 && got.is_some() && self.validator.as_deref() != got {
            return Err((2, "el recurso cambio".into()));
        }
        // Sin `Content-Range` (un 200) se empieza por el byte 0: opaca y no la primera, se olfatea otra vez.
        let mut first = Vec::new();
        if opaque && later && head.content_range().is_none() {
            first = sniff_start(p, &mut fetch)?;
        }
        let content_type = head.headers.get("content-type").unwrap_or("").to_string();
        let encoded = head.headers.get("content-encoding").is_some_and(|e| !matches!(e.trim().to_ascii_lowercase().as_str(), "" | "identity"));
        let total = match head.content_range() {
            Some(r) if r.start == from => r.total,
            Some(_) => return Err((2, "rango inesperado".into())),
            None => {
                self.ranges = false;
                self.skip = offset;
                head.content_length.filter(|_| !encoded)
            }
        };
        if self.ranges {
            self.skip = 0;
        }
        let n = self.skip.min(first.len() as u64);
        first.drain(..n as usize);
        self.skip -= n;
        self.rest = first;
        if self.validator.is_none() {
            let strong = head.headers.get("etag").filter(|e| !e.trim_start().starts_with("W/"));
            self.validator = strong.or_else(|| head.headers.get("last-modified")).map(str::to_string);
        }
        self.pos = offset;
        self.fetch = Some(fetch);
        Ok(Head { total, content_type })
    }

    /// Si la conexion se puede soltar y volver a pedir donde iba: hay que saber cuanto falta, y el
    /// servidor tiene que atender rangos.
    fn releasable(&self, total: Option<u64>) -> bool {
        self.fetch.is_some() && self.ranges && !matches!(self.source, Source::Blob) && total.is_some_and(|t| self.pos < t)
    }

    /// Espera un poco al siguiente trozo y lo deja en `rest`.
    fn next(&mut self) -> Step {
        if !self.rest.is_empty() {
            return Step::Data;
        }
        let Some(f) = &mut self.fetch else { return Step::End };
        match f.recv_timeout(Duration::from_millis(50)) {
            Err(()) | Ok(Some(Event::Progress { .. } | Event::Head(_))) => Step::Wait,
            Ok(Some(Event::Data(mut d))) => {
                let n = self.skip.min(d.len() as u64);
                d.drain(..n as usize);
                self.skip -= n;
                self.rest = d;
                if self.rest.is_empty() { Step::Wait } else { Step::Data }
            }
            Ok(Some(Event::Done { .. })) => {
                self.fetch = None;
                Step::End
            }
            Ok(Some(Event::Error(_)) | None) => {
                self.fetch = None;
                Step::Broken
            }
        }
    }
}

/// Primeros bytes de una respuesta (hasta 64), para olfatearla: si no son audio ni video, una
/// respuesta opaca no se decodifica (ORB).
fn sniff_start(p: &Player, fetch: &mut Fetch) -> Result<Vec<u8>, Failure> {
    let mut first = Vec::new();
    while first.len() < 64 {
        match fetch.recv_timeout(Duration::from_millis(100)) {
            _ if p.closed() => return Err((2, String::new())),
            Err(()) | Ok(Some(Event::Progress { .. } | Event::Head(_))) => {}
            Ok(Some(Event::Data(d))) => first.extend_from_slice(&d),
            Ok(Some(Event::Done { .. })) => break,
            Ok(Some(Event::Error(_)) | None) => return Err((2, "descarga interrumpida".into())),
        }
    }
    if !sillar_net::orb::is_media(&first) {
        return Err((4, "respuesta bloqueada".into()));
    }
    Ok(first)
}

/// Envia al proceso de medios, esperando si su cola esta llena.
fn send(p: &Player, proc: &Process, m: &ToMedia) -> bool {
    let bytes = m.encode();
    loop {
        if p.closed() {
            return false;
        }
        match proc.chan.send(bytes.clone()) {
            Ok(()) => return true,
            Err(IpcError::QueueFull) => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => return false,
        }
    }
}

/// Abre el medio y atiende su descarga hasta que se cierre. Se ejecuta en su propio hilo.
pub(crate) fn run(inner: &Arc<Inner>, p: &Arc<Player>, source: &Source, request: &Request, mime: &str) -> Result<(), Failure> {
    // Lo mas probable es MP4, MP3, AAC o WAV: su proceso arranca mientras llegan los primeros
    // bytes. Solo WebM necesita el otro perfil, y se adivina por lo que dice la pagina.
    let hint = |s: &str| s.to_ascii_lowercase().contains("webm");
    if !hint(mime) && !hint(request.url.path()) {
        inner.prewarm(p.host, MediaProfile::Strict);
    }
    let mut d = Download { source, request, fetch: None, pos: 0, rest: Vec::new(), skip: 0, ranges: true, validator: None, final_url: None };
    let head = d.start(p, 0)?;
    // Primeros bytes, para saber que es.
    let mut first = Vec::new();
    while first.len() < 64 {
        if p.closed() {
            return Ok(());
        }
        match d.next() {
            Step::Data => first.append(&mut d.rest),
            Step::Wait => {}
            Step::End => break,
            Step::Broken => return Err((2, "descarga interrumpida".into())),
        }
    }
    // ORB: una respuesta opaca solo se decodifica si su comienzo es audio o video.
    if lock(&p.opaque).unwrap_or(false) && !sillar_net::orb::is_media(&first) {
        return Err((4, "respuesta bloqueada".into()));
    }
    let kind = Container::detect(&first, &head.content_type, mime).ok_or((4, "formato desconocido".to_string()))?;
    let total = head.total.or_else(|| d.fetch.is_none().then_some(first.len() as u64));
    *lock(&p.length) = total;
    d.rest = first;

    let proc = open(inner, p, Some(kind), total)?;
    let Some(proc) = proc else { return Ok(()) };
    pump(p, &proc, &mut d, total)
}

/// Ordenes y bytes de Media Source Extensions que se guardan antes de conocer las pistas: lo
/// que cabe en la cuota de un `SourceBuffer` (150 MB) con margen.
const MAX_EARLY_OPS: usize = 1 << 16;
const MAX_EARLY_BYTES: usize = 160 << 20;

/// Bytes en secciones de memoria compartida que el proceso de medios aun no ha leido, por documento
/// y entre todos; con mas, se descartan (cada renderer anade a 64 MiB/s con rafagas de 256 MiB: solo
/// se llega con el proceso de medios parado o con un renderer hostil).
const MAX_QUEUED_DOCUMENT: usize = 320 << 20;
const MAX_QUEUED_TOTAL: usize = 768 << 20;
/// Lo menos que cuenta una seccion (un bloque de direcciones): acota tambien cuantas hay.
const SECTION_GRAIN: usize = 64 << 10;

/// Lo que hay en cola en secciones, por documento.
#[derive(Default)]
pub(crate) struct Queued(Mutex<HashMap<(PageId, DocumentId), usize>>);

/// El sitio que ocupa una seccion en esa cola hasta que se suelta.
struct Reservation {
    cost: usize,
    queued: Arc<Queued>,
    document: (PageId, DocumentId),
}

impl Reservation {
    fn new(len: usize, queued: &Arc<Queued>, document: (PageId, DocumentId)) -> Option<Reservation> {
        let cost = len.next_multiple_of(SECTION_GRAIN);
        let mut held = lock(&queued.0);
        let total: usize = held.values().sum();
        let here = held.get(&document).copied().unwrap_or(0);
        if here + cost > MAX_QUEUED_DOCUMENT || total + cost > MAX_QUEUED_TOTAL {
            return None;
        }
        held.insert(document, here + cost);
        Some(Reservation { cost, queued: queued.clone(), document })
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut held = lock(&self.queued.0);
        if let Some(n) = held.get_mut(&self.document) {
            *n = n.saturating_sub(self.cost);
            if *n == 0 {
                held.remove(&self.document);
            }
        }
    }
}

/// Una seccion que un renderer dice haber dejado. Recogerla es operar sobre un handle que el elige, y
/// cerrar uno que no sea lo que dice (un archivo o una tuberia suyos) puede no volver: nunca se hace
/// en el hilo de la interfaz, sino en el del reproductor y, si no se va a usar, en el de
/// [`closer`]. Sin recogerla, al soltarla se manda cerrar.
pub(crate) struct Offer {
    left: Option<Left>,
    closer: Closer,
}

/// Lo que queda por recoger.
pub(crate) struct Left {
    renderer: Arc<SandboxedProcess>,
    value: u64,
}

/// Hacia el hilo que cierra lo que no se llega a usar.
pub(crate) type Closer = std::sync::mpsc::Sender<Left>;

/// El hilo que cierra en los renderers las secciones que no se van a usar.
pub(crate) fn closer() -> Closer {
    let (tx, rx) = std::sync::mpsc::channel::<Left>();
    let _ = std::thread::Builder::new().name("sillar-medios-secciones".into()).stack_size(128 << 10).spawn(move || {
        for left in rx {
            // Con longitud 0 solo se cierra.
            let _ = SharedMemory::take_from(left.renderer.peer(), SharedHandle(left.value), 0);
        }
    });
    tx
}

impl Offer {
    pub(crate) fn new(renderer: Arc<SandboxedProcess>, value: u64, closer: Closer) -> Offer {
        Offer { left: Some(Left { renderer, value }), closer }
    }

    fn take(mut self, len: usize) -> Option<SharedMemory> {
        let left = self.left.take()?;
        SharedMemory::take_from(left.renderer.peer(), SharedHandle(left.value), len).ok()
    }
}

impl Drop for Offer {
    fn drop(&mut self) {
        if let Some(left) = self.left.take() {
            let _ = self.closer.send(left);
        }
    }
}

/// Las secciones pasadas al proceso de medios que aun no ha dicho que leyo, por su handle alli.
/// Cuentan hasta entonces: un proceso parado no acumula memoria sin fin.
#[derive(Default)]
pub(crate) struct Sent(HashMap<u64, VecDeque<(SharedMemory, Reservation)>>);

impl Sent {
    /// El proceso de medios leyo la de `section` (el valor se puede haber reutilizado: la mas vieja).
    pub(crate) fn taken(&mut self, section: u64) {
        if let Some(q) = self.0.get_mut(&section) {
            q.pop_front();
            if q.is_empty() {
                self.0.remove(&section);
            }
        }
    }
}

/// Una orden camino del proceso de medios y, si sus bytes van en memoria compartida, la seccion.
pub(crate) struct MseItem {
    op: MseOp,
    section: Option<(Offer, Reservation)>,
}

/// Hacia el hilo que alimenta un reproductor de `MediaSource`.
pub(crate) struct MseSender {
    tx: std::sync::mpsc::Sender<MseItem>,
}

pub(crate) fn mse_channel() -> (MseSender, std::sync::mpsc::Receiver<MseItem>) {
    let (tx, rx) = std::sync::mpsc::channel();
    (MseSender { tx }, rx)
}

impl MseSender {
    pub(crate) fn send(&self, op: MseOp) {
        let _ = self.tx.send(MseItem { op, section: None });
    }

    /// Con su seccion, si cabe en lo que el documento y todos pueden tener en cola; si no, se cierra.
    pub(crate) fn send_shared(&self, op: MseOp, offer: Offer, queued: &Arc<Queued>, document: (PageId, DocumentId)) {
        let MseOp::Shared { len, .. } = op else { return };
        if let Some(reservation) = Reservation::new(len as usize, queued, document) {
            let _ = self.tx.send(MseItem { op, section: Some((offer, reservation)) });
        }
    }
}

/// Pasa una orden al proceso de medios. Una con seccion la recoge aqui del renderer y la pasa en
/// solo lectura; si no es lo que dice ser, la orden se pierde (y sus muestras fallan alli).
fn forward(p: &Player, proc: &Process, item: MseItem) -> bool {
    let MseItem { mut op, section } = item;
    let (Some((offer, reservation)), MseOp::Shared { section: handle, len, .. }) = (section, &mut op) else {
        return send(p, proc, &ToMedia::Mse { player: p.key, op });
    };
    let Some(memory) = offer.take(*len as usize) else { return true };
    let Ok(theirs) = memory.share_with(proc.process.peer(), SharedAccess::ReadOnly) else { return false };
    *handle = theirs.0;
    lock(&proc.sent).0.entry(theirs.0).or_default().push_back((memory, reservation));
    // El handle ya esta alli: el mensaje sale aunque el reproductor se cierre, para que lo cierre. Si
    // el proceso deja de leer, el canal se rompe por su plazo de escritura.
    let bytes = ToMedia::Mse { player: p.key, op }.encode();
    loop {
        match proc.chan.send(bytes.clone()) {
            Ok(()) => return true,
            Err(IpcError::QueueFull) => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => return false,
        }
    }
}

/// Bytes que ocupa una orden guardada (los de las muestras y su lista; lo demas es poco).
fn op_bytes(op: &MseOp) -> usize {
    match op {
        MseOp::Data { data, .. } => data.0.len(),
        MseOp::Shared { len, .. } => *len as usize,
        MseOp::Frames { frames, .. } => frames.len().saturating_mul(std::mem::size_of::<sillar_protocol::MseFrame>()),
        MseOp::Tracks { tracks } => tracks.iter().map(|t| t.config.0.len() + 32).sum(),
        MseOp::Remove { .. } | MseOp::End { .. } => 32,
    }
}

/// Reproductor de un `MediaSource`: espera a tener las pistas y pasa lo que llegue de la pagina.
pub(crate) fn run_mse(inner: &Arc<Inner>, p: &Arc<Player>, rx: &std::sync::mpsc::Receiver<MseItem>) -> Result<(), Failure> {
    let mut early = Vec::new();
    let mut early_bytes = 0usize;
    // Hasta las pistas no hay reproductor: lo que llegue antes se guarda, acotado en mensajes y
    // en bytes (la cuota de la pagina la cuenta un renderer que puede estar comprometido).
    // Sin plazo: al cerrar el reproductor se suelta el emisor (`Player::stop`) y `recv` vuelve
    // en el acto; un hilo nunca espera a un reproductor cerrado.
    let first = loop {
        if p.closed() {
            return Ok(());
        }
        match rx.recv() {
            Ok(item @ MseItem { op: MseOp::Tracks { .. }, .. }) => break item,
            Ok(item) => {
                early_bytes = early_bytes.saturating_add(op_bytes(&item.op));
                if early.len() >= MAX_EARLY_OPS || early_bytes > MAX_EARLY_BYTES {
                    return Err((3, "demasiados datos antes de las pistas".into()));
                }
                early.push(item);
            }
            Err(_) => return Ok(()),
        }
    };
    let Some(proc) = open(inner, p, None, None)? else { return Ok(()) };
    for item in std::iter::once(first).chain(early) {
        if !forward(p, &proc, item) {
            return Ok(());
        }
    }
    loop {
        if p.closed() {
            return Ok(());
        }
        match rx.recv() {
            Ok(item) => {
                if !forward(p, &proc, item) {
                    return Ok(());
                }
            }
            Err(_) => return Ok(()),
        }
    }
}

/// Crea la memoria compartida, el reloj y el reproductor en su proceso de medios. Sin
/// contenedor: Media Source Extensions.
fn open(inner: &Arc<Inner>, p: &Arc<Player>, kind: Option<Container>, total: Option<u64>) -> Result<Option<Arc<Process>>, Failure> {
    let profile = if crate::media::EXTENSIONS_PROFILE && kind.is_some_and(|k| k.needs_extensions()) { MediaProfile::Extensions } else { MediaProfile::Strict };
    // Con WebM desactivado esto falla: el elemento recibe «fuente no admitida».
    let proc = inner.process((p.host, profile)).map_err(|e| (4, e))?;
    let err = |_| (3u8, "memoria compartida".to_string());
    let control = SharedMemory::create(CONTROL_LEN).map_err(err)?;
    let audio = SharedMemory::create(ring_len(RING_FRAMES)).map_err(err)?;
    let to_renderer = control.share_with(p.renderer.peer(), SharedAccess::ReadOnly).map_err(err)?;
    let media = proc.process.peer();
    let hc = control.share_with(media, SharedAccess::ReadWrite).map_err(err)?;
    let ha = audio.share_with(media, SharedAccess::ReadWrite).map_err(err)?;
    // Video H.264 en el proceso de GPU del perfil si lo hay.
    let gpu = inner.gpu_h264(p.incognito);
    let message = match kind {
        Some(kind) => ToMedia::Open {
            player: p.key,
            container: kind as u8,
            length: total.and_then(|l| i64::try_from(l).ok()).unwrap_or(-1),
            seekable: total.is_some(),
            control: hc.0,
            audio: ha.0,
            audio_len: audio.len() as u64,
            gpu,
        },
        None => ToMedia::OpenMse { player: p.key, control: hc.0, audio: ha.0, audio_len: audio.len() as u64, gpu },
    };
    let mixer = inner.mixer();
    if !mixer.add(p.key, Arc::new(Shm(control)), Shm(audio)) {
        return Err((3, "reloj".into()));
    }
    if lock(&inner.muted).contains(&p.page) {
        mixer.set_tab_muted(p.key, true);
    }
    if lock(&inner.hidden).contains(&p.page) {
        mixer.set_hidden(p.key, true);
    }
    p.tell(MediaEvent::Control { handle: to_renderer.0 });
    *lock(&p.process) = Some(proc.clone());
    if !send(p, &proc, &message) {
        // Se cerro entre medias, o el proceso murio y ya se aviso.
        let closed = p.closed();
        p.close();
        mixer.remove(p.key);
        return if closed { Ok(None) } else { Err((3, "el decodificador se cerro".into())) };
    }
    // La GPU paso a estar disponible mientras se abria: su aviso (`set_gpu_compositing`) no
    // llego a este reproductor, que aun no tenia proceso o al que el proceso aun no conocia. Sin el,
    // un HEVC (solo por hardware) esperaria en vano y un H.264 seguiria por software.
    if !gpu && inner.gpu_h264(p.incognito) {
        proc.control(&ToMedia::GpuReady { player: p.key });
    }
    // Lo que se ordeno antes de estar listo, y a partir de aqui las ordenes van directas.
    let mut e = lock(&p.early);
    e.open = true;
    // Antes de que suene nada.
    if e.capture {
        super::media::capture_sound(inner, &mixer, p);
    }
    if let Some((v, m)) = e.volume {
        mixer.set_volume(p.key, v, m);
    }
    if let Some(r) = e.rate {
        mixer.set_rate(p.key, r);
    }
    if let Some(on) = e.preserves_pitch {
        mixer.set_preserves_pitch(p.key, on);
    }
    if e.hidden {
        proc.control(&ToMedia::Visible { player: p.key, visible: false });
    }
    if e.preload {
        proc.control(&ToMedia::Preload { player: p.key, full: true });
    }
    if let Some((ticks, seq)) = e.seek.take() {
        mixer.seek(p.key, ticks);
        proc.control(&ToMedia::Seek { player: p.key, ticks, seq });
    }
    if e.playing {
        mixer.play(p.key, true);
    }
    Ok(Some(proc))
}

fn pump(p: &Player, proc: &Process, d: &mut Download<'_>, total: Option<u64>) -> Result<(), Failure> {
    let (mut retries, mut restarts) = (0u32, 0u32);
    let mut stream = 0;
    let mut upto = 0u64;
    loop {
        let asked: Option<Want> = {
            let mut g = lock(&p.want);
            loop {
                if p.closed() {
                    return Ok(());
                }
                if let Some(w) = g.take() {
                    break Some(w);
                }
                if d.pos < upto {
                    break None;
                }
                if d.releasable(total) && !p.playing.load(Ordering::Acquire) {
                    let (next, waited) = p.cv.wait_timeout(g, RELEASE_AFTER).unwrap_or_else(|x| x.into_inner());
                    g = next;
                    if waited.timed_out() && g.is_none() {
                        // La siguiente peticion reabre con un rango desde `pos`.
                        d.fetch = None;
                    }
                } else {
                    g = p.cv.wait(g).unwrap_or_else(|x| x.into_inner());
                }
            }
        };
        if let Some(w) = asked {
            upto = w.upto;
            // Numero nuevo: un salto. El mismo: solo se amplia hasta donde puede llegar.
            if w.stream != stream {
                stream = w.stream;
                if w.offset != d.pos || (d.fetch.is_none() && d.rest.is_empty()) {
                    (restarts, retries) = (restarts + 1, 0);
                    if restarts > MAX_RESTARTS {
                        return Err((2, "demasiados saltos".into()));
                    }
                    if !restart(p, d, w.offset, &mut retries) {
                        d.pos = w.offset;
                        upto = 0;
                        send(p, proc, &ToMedia::DataEnd { player: p.key, stream, offset: w.offset, error: true });
                        continue;
                    }
                }
            }
        }
        match d.next() {
            Step::Data => {
                retries = 0;
                let n = d.rest.len().min(MAX_MEDIA_CHUNK);
                let data: Vec<u8> = d.rest.drain(..n).collect();
                if !send(p, proc, &ToMedia::Data { player: p.key, stream, offset: d.pos, data: sillar_protocol::Bytes(data) }) {
                    return Ok(());
                }
                d.pos += n as u64;
            }
            Step::Wait => {}
            Step::End if total.is_none_or(|t| d.pos >= t) => {
                if total.is_none() {
                    *lock(&p.length) = Some(d.pos);
                }
                upto = 0;
                send(p, proc, &ToMedia::DataEnd { player: p.key, stream, offset: d.pos, error: false });
            }
            // Cuerpo mas corto de lo anunciado o conexion cortada: se sigue por donde iba.
            Step::End | Step::Broken => {
                let at = d.pos;
                if !restart(p, d, at, &mut retries) {
                    upto = 0;
                    send(p, proc, &ToMedia::DataEnd { player: p.key, stream, offset: at, error: true });
                }
            }
        }
    }
}

/// Reabre la descarga en `offset`, con unos pocos reintentos espaciados.
fn restart(p: &Player, d: &mut Download<'_>, offset: u64, retries: &mut u32) -> bool {
    loop {
        if *retries > 0 {
            std::thread::sleep(Duration::from_millis(250 * u64::from(*retries)));
        }
        *retries += 1;
        if p.closed() || *retries > MAX_RETRIES + 1 {
            return false;
        }
        if d.start(p, offset).is_ok() {
            return true;
        }
    }
}

#[cfg(test)]
mod early_tests {
    use super::*;

    /// Las secciones en cola tienen tope por documento y en total, y al soltarse lo devuelven.
    #[test]
    fn queued_sections_are_bounded() {
        let queued = Arc::new(Queued::default());
        let len = sillar_protocol::MAX_MSE_SHARED;
        let take = |doc| Reservation::new(len, &queued, (1, doc));
        let per_document = MAX_QUEUED_DOCUMENT / len;
        let first: Vec<_> = (0..per_document + 3).filter_map(|_| take(1)).collect();
        assert_eq!(first.len(), per_document);
        // Otros documentos caben hasta el total.
        let others: Vec<_> = (2..5).flat_map(|doc| (0..per_document).map(move |_| doc)).filter_map(take).collect();
        assert_eq!(others.len(), MAX_QUEUED_TOTAL / len - per_document);
        assert!(take(9).is_none());
        drop((first, others));
        assert!(lock(&queued.0).is_empty());
        // Una pequena tambien cuenta: no puede haber sin fin.
        let small = Reservation::new(1, &queued, (1, 1)).unwrap();
        assert_eq!(small.cost, SECTION_GRAIN);
    }

    /// Lo leido por el proceso de medios deja de contar, por orden aunque se repita el handle.
    #[test]
    fn what_the_media_process_has_read_stops_counting() {
        let queued = Arc::new(Queued::default());
        let mut sent = Sent::default();
        for len in [1usize << 20, 2 << 20] {
            let pair = (SharedMemory::create(len).unwrap(), Reservation::new(len, &queued, (1, 1)).unwrap());
            sent.0.entry(40).or_default().push_back(pair);
        }
        let held = || lock(&queued.0).values().sum::<usize>();
        sent.taken(7);
        assert_eq!(held(), 3 << 20);
        sent.taken(40);
        assert_eq!(held(), 2 << 20);
        sent.taken(40);
        sent.taken(40);
        assert!(held() == 0 && sent.0.is_empty());
    }

    /// Lo guardado antes de las pistas se cuenta en bytes: 65 536 ordenes de 256 KiB serian
    /// 16 GiB.
    #[test]
    fn early_data_is_counted_in_bytes() {
        let data = MseOp::Data { track: 1, data: sillar_protocol::Bytes(vec![0; 256 << 10]) };
        assert_eq!(op_bytes(&data), 256 << 10);
        assert!((MAX_EARLY_BYTES / op_bytes(&data)) < MAX_EARLY_OPS);
        assert!(op_bytes(&MseOp::End { ended: true }) > 0);
        assert_eq!(
            op_bytes(&MseOp::Frames { track: 1, frames: vec![sillar_protocol::MseFrame { pts: 0, dts: 0, duration: 1, size: 1, key: true, discard: 0 }; 3] }),
            3 * std::mem::size_of::<sillar_protocol::MseFrame>()
        );
    }
}
