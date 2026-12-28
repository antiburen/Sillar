//! `<audio>` y `<video>` de un documento.
//!
//! Cada elemento tiene su maquina de estados ([`sillar_media::element`]), que comparten los
//! scripts, los controles nativos y el reproductor. El reproductor es del anfitrion: aqui se
//! le dan ordenes y se lee su memoria compartida (reloj y fotogramas).
//!
//! Un fotograma nuevo solo se convierte a BGRA cuando se va a pintar, y a mitad de resolucion
//! si el hueco es pequeno. Los buferes se reutilizan.
//!
//! Un video que nadie ve (pestana oculta o fuera de la ventana) y que no suena se para de
//! verdad: ni reloj, ni descarga, ni decodificacion. Si suena, solo deja de decodificar imagen.

use crate::host::MediaCors;
use crate::util::trim;
use crate::w;
use sillar_dom::{Document, NodeId};
use sillar_gfx::Image;
use sillar_media::element::{Command, Element, Markup, Network, Out, Source, Update};
use sillar_media::mime::Formats;
use sillar_media::shared::{Control, FrameReader, SharedBytes};
use sillar_media::yuv::{Converter, Matrix};
use sillar_url::Url;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

mod extra;
mod live;
mod pip;
mod step;
pub use step::Look;

/// Elementos con estado a la vez; los que pasen de aqui no cargan nada.
const MAX_MEDIA: usize = 256;
/// Buferes de fotograma que se conservan por video.
const POOL: usize = 3;
/// Los controles de un video se ocultan tras este tiempo sin mover el raton.
pub const CONTROLS_IDLE: Duration = Duration::from_secs(3);
type Mem = Box<dyn SharedBytes>;

/// Novedad del reproductor `player` que abrio `Host::media_open` (del motor).
pub enum MediaUpdate {
    /// Bloque de control (ver [`sillar_media::shared::Control`]), de solo lectura.
    Control(Box<dyn SharedBytes + Send>),
    /// Memoria de fotogramas para video de ese tamano, de solo lectura.
    Frames {
        memory: Box<dyn SharedBytes>,
        width: u32,
        height: u32,
    },
    /// Como quedo la respuesta: opaca si algun salto fue a otro origen sin CORS. Hasta que
    /// llega, los fotogramas se tratan como de otro origen.
    Origin {
        opaque: bool,
    },
    /// El video se decodifica en el proceso de GPU: su fotograma no esta en la memoria
    /// compartida y hay que pedirlo al anfitrion.
    Decoder {
        gpu: bool,
    },
    State(Update),
    /// Anillo de muestras de una salida de Web Audio (lectura y escritura).
    AudioRing(Box<dyn SharedBytes + Send>),
    /// Respuesta a `Command::Capture`: el anillo donde el navegador escribe el sonido del elemento
    /// (lectura y escritura, por la posicion del lector) y otra vista del bloque de control.
    CaptureRing {
        ring: Box<dyn SharedBytes + Send>,
        control: Box<dyn SharedBytes + Send>,
    },
}

/// Orden pendiente para el anfitrion.
pub enum Order {
    Open {
        player: u32,
        node: NodeId,
        url: String,
        cors: MediaCors,
        mime: String,
        object: Option<u64>,
    },
    Command(u32, Command),
    Close(u32, NodeId),
    /// Cierra el reproductor de un elemento que se queda sin datos.
    Release(u32),
    /// Datos del `MediaSource` adjunto.
    Mse(u32, w::MseRequest),
    /// La ventana flotante, para ese reproductor; el tamano natural del video.
    Pip(u32, crate::host::PictureInPictureAsk, (u32, u32)),
}

pub struct Media {
    pub el: Element,
    /// Con un `MediaStream` en `srcObject` no hay reproductor: su reloj.
    pub live: Option<live::Live>,
    pub player: Option<u32>,
    pub control: Option<Control<Mem>>,
    frames: Option<FrameReader<Mem>>,
    /// Tras un cambio de tamano, la memoria del nuevo mientras no se ve.
    next: Option<FrameReader<Mem>>,
    /// Numero del ultimo fotograma convertido, y si se hizo a media resolucion.
    seen: Option<(u32, bool)>,
    picture: Option<Arc<Image>>,
    pool: Vec<Arc<Image>>,
    /// Ya se reprodujo o se salto: no se vuelve al `poster`.
    pub started: bool,
    connected: bool,
    /// Ultima visibilidad comunicada al reproductor.
    watched: bool,
    /// Lo ultimo que se le dijo de si es pequeno o casi no se ve.
    ambient: bool,
    /// En la ventana flotante: el reproductor y el tamano natural que sabe el anfitrion.
    pub pip: Option<(u32, (u32, u32))>,
    /// El usuario pidio los controles, o quitarlos, en el menu contextual.
    pub controls: Option<bool>,
    /// `controlslist="nofullscreen"` fuera de la pantalla completa: sin su boton.
    pub no_fullscreen: bool,
    /// Las pistas de subtitulos y si su menu esta abierto.
    pub choices: Vec<w::TrackChoice>,
    pub choosing: bool,
    /// La fila del menu que senala el teclado; sin ninguna si aun no se ha usado.
    pub highlight: Option<u8>,
    /// Ultimo movimiento del raton sobre los controles.
    pub touched: Option<Instant>,
    looping: bool,
    /// Ultimo `loop` comunicado, y a que reproductor.
    loop_sent: Option<(u32, bool)>,
    /// El anfitrion compone la imagen: la pagina no convierte ni repinta cada fotograma.
    overlay: bool,
    /// El reproductor es de un `MediaSource` de la pagina; su duracion la lleva este.
    pub mse: bool,
    /// `srcObject`: el numero de su `MediaSourceHandle`. Manda sobre `src` y los `<source>`.
    object: Option<u64>,
    mse_duration: i64,
    /// La misma, exacta en segundos (la de la pagina).
    mse_seconds: f64,
    /// Ya se dieron los metadatos de sus pistas (los del reproductor llegan despues y sobran).
    mse_meta: bool,
    /// Las pistas que el reproductor conoce, y cuales son de imagen.
    mse_tracks: Vec<(u32, bool)>,
    /// El navegador dijo que la respuesta del reproductor actual no es opaca: sus fotogramas
    /// no ensucian un lienzo. Se decide con la descarga, no con el `crossorigin` de ahora.
    clean: Option<bool>,
    /// Decodificado en el proceso de GPU (aviso del navegador).
    gpu: bool,
    /// Un script cambio sus pistas de texto, o alguna esta activada: hay que repasarlas.
    pub tracks_dirty: bool,
    pub tracks_watch: bool,
    /// Entradas de subtitulos que se ven ahora.
    pub cues: Vec<w::ShownCue>,
    /// Fotogramas que habia al pedir `requestVideoFrameCallback` (`None`: nadie espera).
    pub frame_wait: Option<u32>,
    /// Su sonido va al grafo de la pagina (`createMediaElementSource`): desde entonces, siempre.
    capture: Option<std::sync::Arc<crate::webaudio::Capture>>,
    /// El reproductor al que ya se le pidio.
    captured: Option<u32>,
    /// Ya se aviso de que un origen ajeno sin CORS suena a ceros.
    warned: bool,
}

impl Media {
    pub fn clock(&self) -> Option<i64> {
        match &self.live {
            Some(live) => Some(live.clock()),
            None => self.control.as_ref().map(Control::clock),
        }
    }
    pub fn time(&self) -> f64 {
        self.el.current_time(self.clock())
    }
    /// Se muestra el `poster` en vez de la imagen del video.
    pub fn shows_poster(&self) -> bool {
        !self.started
    }
}

#[derive(Default)]
pub struct Medias {
    pub map: HashMap<NodeId, Media>,
    next: u32,
    formats: Option<Formats>,
    allowed: Option<fn(&Url) -> bool>,
    /// El usuario toco la pagina: ya puede sonar.
    pub activated: bool,
    /// El documento tiene una pista de captura viva: mientras, tambien puede.
    pub capturing: bool,
    pub orders: Vec<Order>,
    pub notices: Vec<(NodeId, w::MediaNotice)>,
    pub pip_notices: Vec<(NodeId, w::PipNotice)>,
    /// Elementos cuyo tamano natural cambio.
    pub resized: Vec<NodeId>,
    /// Salidas de los `AudioContext`, con numeros de reproductor de este mismo espacio.
    pub audio: crate::webaudio::Outputs,
    /// El medio que ensenan los controles del sistema y lo ultimo que se les conto (y si estaba
    /// saltando).
    pub panel: Option<NodeId>,
    pub panel_told: Option<(crate::host::MediaPanel, bool)>,
}

pub fn is_media(doc: &Document, n: NodeId) -> bool {
    doc.element(n).is_some_and(|e| e.is_html("audio") || e.is_html("video"))
}

/// `loading="lazy"`.
pub fn lazy(doc: &Document, n: NodeId) -> bool {
    doc.attr(n, "loading").is_some_and(|l| trim(l).eq_ignore_ascii_case("lazy"))
}

/// Contenedores y codecs que traen todas las ediciones normales de Windows: vale mientras el
/// anfitrion averigua los de verdad, al arrancar.
fn assumed() -> Formats {
    Formats::new(["mp4", "mp3file", "adts", "wav", "h264", "aac", "mp3"].iter().map(|s| s.to_string()).collect())
}

impl Medias {
    /// `allowed` dice que direcciones se pueden pedir; sin el, ninguna.
    pub fn new(formats: Option<Formats>, allowed: fn(&Url) -> bool) -> Medias {
        Medias { formats, allowed: Some(allowed), ..Medias::default() }
    }

    /// Salida para un `AudioContext`: un numero de reproductor nuevo.
    pub fn audio_open(&mut self, rate: f32, channels: u32) -> Option<u32> {
        let player = self.next.wrapping_add(1).max(1);
        self.audio.open(player, rate, channels).then(|| {
            self.next = player;
            player
        })
    }

    pub fn formats(&self) -> Formats {
        self.formats.clone().unwrap_or_else(assumed)
    }

    pub fn set_formats(&mut self, f: Formats) {
        self.formats = Some(f);
    }

    pub fn get(&self, n: NodeId) -> Option<&Media> {
        self.map.get(&n)
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Algun medio retiene el `load` de la ventana (ver [`Element::delays_load`]).
    pub fn delays_load(&self) -> bool {
        self.map.values().any(|m| m.el.delays_load())
    }

    /// Algun elemento tiene un reproductor abierto (o a punto de abrirse).
    pub fn has_players(&self) -> bool {
        self.map.values().any(|m| m.player.is_some()) || !self.orders.is_empty() || !self.audio.is_empty()
    }

    /// Tamano natural del video, si ya se conoce.
    pub fn size(&self, n: NodeId) -> Option<(u32, u32)> {
        self.map.get(&n).map(|m| (m.el.width, m.el.height)).filter(|s| s.0 > 0 && s.1 > 0)
    }

    /// Tamano en pixeles del fotograma actual de un video. Con pixeles que no son cuadrados no es
    /// su tamano natural, que es el que se ve.
    pub fn frame_size(&self, n: NodeId) -> Option<(u32, u32)> {
        self.map.get(&n).and_then(Media::frame_size).or_else(|| self.size(n))
    }

    /// Reproductor de `n` si ya ha mostrado algun fotograma (en el anillo o, si se decodifica en
    /// la GPU, solo contado): se puede componer fuera. Antes no se abre hueco, que el anfitrion
    /// llenaria de negro: un video sin `poster` que aun no tiene imagen (o que fallo antes de
    /// tenerla) no tapa lo que hay debajo, como en Chrome.
    pub fn overlay_player(&self, n: NodeId) -> Option<u32> {
        self.map
            .get(&n)
            .filter(|m| m.frames.as_ref().is_some_and(|f| f.peek().is_some()) || m.control.as_ref().is_some_and(|c| c.frame_seq() != 0))
            .and_then(|m| m.player)
    }

    pub fn set_overlay(&mut self, n: NodeId, on: bool) {
        if let Some(m) = self.map.get_mut(&n) {
            m.overlay = on;
            if on {
                // Los fotogramas convertidos ya no hacen falta.
                (m.picture, m.seen) = (None, None);
                m.pool.clear();
            }
        }
    }

    /// Lo que dice ahora el marcado del elemento.
    fn markup(&self, doc: &Document, n: NodeId, base: &Url) -> Markup {
        let Some(e) = doc.element(n) else { return Markup::default() };
        let formats = self.formats();
        let allowed = self.allowed;
        let resolve = |s: &str| {
            let s = trim(s);
            let u = (!s.is_empty()).then(|| base.join(s).ok()).flatten()?;
            // `blob:` puede ser un `MediaSource` de la pagina (se resuelve al abrir).
            // Un documento del disco tambien pide sus medios: cuales, lo decide el navegador.
            let disk = u.scheme() == "file" && base.scheme() == "file";
            (allowed.is_some_and(|f| f(&u)) || disk || u.scheme() == "blob").then(|| u.as_str().to_string())
        };
        let source = |c: NodeId| {
            let e = doc.element(c).filter(|e| e.is_html("source"))?;
            let mime = e.attr("type").map(|t| trim(t).to_string()).unwrap_or_default();
            let url = e.attr("src").and_then(resolve).filter(|_| formats.worth_trying(&mime));
            Some(Source { url, mime })
        };
        let object = self.map.get(&n).and_then(|m| m.object);
        Markup {
            // Con `srcObject` la fuente es el objeto: una direccion propia que solo sirve para
            // que la maquina de estados distinga uno de otro (no se pide a nadie).
            src: match object {
                Some(id) => Some(Source { url: Some(format!("blob:object/{id}")), mime: String::new() }),
                None => e.attr("src").map(|s| Source { url: resolve(s), mime: String::new() }),
            },
            sources: match object {
                Some(_) => Vec::new(),
                None => doc.children(n).filter_map(source).take(sillar_media::element::MAX_SOURCES).collect(),
            },
            autoplay: e.attr("autoplay").is_some(),
            looping: e.attr("loop").is_some(),
            preload_none: e.attr("preload").is_some_and(|p| trim(p).eq_ignore_ascii_case("none")),
            preload_auto: e.attr("preload").is_some_and(|p| p.is_empty() || p.eq_ignore_ascii_case("auto")),
            lazy: lazy(doc, n),
        }
    }

    /// Estado del elemento, creandolo si hace falta.
    fn entry(&mut self, doc: &Document, n: NodeId) -> Option<&mut Media> {
        if !is_media(doc, n) {
            return None;
        }
        if !self.map.contains_key(&n) && self.map.len() >= MAX_MEDIA {
            return None;
        }
        let m = self.map.entry(n).or_insert_with(|| Media {
            el: Element::new(doc.attr(n, "muted").is_some()),
            live: None,
            player: None,
            control: None,
            frames: None,
            next: None,
            seen: None,
            picture: None,
            pool: Vec::new(),
            started: false,
            pip: None,
            controls: None,
            no_fullscreen: false,
            choices: Vec::new(),
            choosing: false,
            highlight: None,
            connected: false,
            watched: true,
            ambient: false,
            touched: None,
            looping: false,
            loop_sent: None,
            overlay: false,
            mse: false,
            object: None,
            mse_duration: -1,
            mse_seconds: f64::INFINITY,
            mse_meta: false,
            mse_tracks: Vec::new(),
            tracks_dirty: false,
            tracks_watch: false,
            cues: Vec::new(),
            frame_wait: None,
            clean: None,
            gpu: false,
            capture: None,
            captured: None,
            warned: false,
        });
        Some(m)
    }

    /// El sonido de `n` pasa a ser del grafo (ver `w::Host::media_capture`).
    pub fn capture(&mut self, doc: &Document, n: NodeId) -> Option<std::sync::Arc<dyn w::capture::AudioFeed>> {
        let capture = self.entry(doc, n)?.capture.get_or_insert_with(Default::default).clone();
        Some(std::sync::Arc::new(crate::webaudio::Feed(capture)))
    }

    /// Los reproductores de un elemento capturado a los que aun no se les ha pedido su sonido.
    pub fn pending_captures(&mut self) -> Vec<u32> {
        let mut out = Vec::new();
        for m in self.map.values_mut() {
            if let (Some(_), Some(p)) = (&m.capture, m.player)
                && m.captured != Some(p)
            {
                m.captured = Some(p);
                out.push(p);
            }
        }
        out.sort_unstable();
        out
    }

    /// Las direcciones capturadas que suenan a ceros y aun no se han avisado.
    pub fn silenced_captures(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        for m in self.map.values_mut() {
            if m.capture.is_some() && m.clean == Some(false) && !m.warned {
                m.warned = true;
                out.push(m.el.current_src.clone());
            }
        }
        out
    }

    /// Aplica `f` al estado del elemento y reparte lo que salga.
    pub fn with<R>(&mut self, doc: &Document, n: NodeId, base: &Url, f: impl FnOnce(&mut Element, &Markup, bool, Option<i64>) -> R) -> Option<R> {
        let markup = self.markup(doc, n, base);
        let activated = self.activated || self.capturing;
        let m = self.entry(doc, n)?;
        m.looping = markup.looping;
        let clock = m.clock();
        let r = f(&mut m.el, &markup, activated, clock);
        m.el.sync_preload(&markup);
        self.collect(doc, n);
        Some(r)
    }

    /// Un elemento con `loading="lazy"` ya esta cerca de lo visible (o no hay que esperar a que
    /// lo este): elige su recurso.
    pub fn reveal(&mut self, doc: &Document, n: NodeId, base: &Url) {
        self.with(doc, n, base, |e, m, _, _| e.stable(&Markup { lazy: false, ..m.clone() }));
    }

    /// Traduce lo que pidio la maquina de estados.
    fn collect(&mut self, doc: &Document, n: NodeId) {
        let Some(m) = self.map.get_mut(&n) else { return };
        for o in m.el.take() {
            match o {
                Out::Fire(name) => {
                    if matches!(name, "play" | "seeking") {
                        m.started = true;
                    }
                    if matches!(name, "resize" | "emptied") {
                        self.resized.push(n);
                    }
                    self.notices.push((n, w::MediaNotice::Fire(name)));
                }
                Out::SourceError(i) => {
                    let source = doc.children(n).filter(|c| doc.element(*c).is_some_and(|e| e.is_html("source"))).nth(i);
                    if let Some(s) = source {
                        self.notices.push((s, w::MediaNotice::Fire("error")));
                    }
                }
                Out::Resolve(p) => self.notices.push((n, w::MediaNotice::Resolve(p))),
                Out::Reject(p, why) => self.notices.push((n, w::MediaNotice::Reject(p, why.name(), why.message()))),
                Out::Open { url, mime } => {
                    self.next = self.next.wrapping_add(1).max(1);
                    let cors = match doc.attr(n, "crossorigin").map(|c| trim(c).to_ascii_lowercase()) {
                        None => MediaCors::None,
                        Some(c) if c == "use-credentials" => MediaCors::UseCredentials,
                        Some(_) => MediaCors::Anonymous,
                    };
                    m.player = Some(self.next);
                    m.live = m.live.as_ref().map(|_| live::Live::default());
                    m.clean = None;
                    m.warned = false;
                    if let Some(capture) = &m.capture {
                        capture.clear();
                    }
                    m.gpu = false;
                    (m.control, m.frames, m.next, m.seen, m.picture) = (None, None, None, None, None);
                    // El aviso pendiente cuenta desde el primer fotograma del medio nuevo.
                    m.frame_wait = m.frame_wait.map(|_| 0);
                    // Un `play()` del mismo script llega antes de que se abra: sigue contando.
                    (m.started, m.watched, m.ambient) = (!m.el.paused, true, false);
                    m.pool.clear();
                    (m.mse, m.mse_duration, m.mse_seconds, m.mse_meta) = (false, -1, f64::INFINITY, false);
                    m.mse_tracks.clear();
                    self.orders.push(Order::Open { player: self.next, node: n, url, cors, mime, object: m.object });
                }
                Out::Close => {
                    if let Some(p) = m.player.take() {
                        self.orders.push(Order::Close(p, n));
                    }
                    (m.control, m.frames, m.next) = (None, None, None);
                    m.frame_wait = m.frame_wait.map(|_| 0);
                    if let Some(capture) = &m.capture {
                        capture.clear();
                    }
                }
                Out::Command(c) => {
                    if let Some(p) = m.player {
                        self.orders.push(Order::Command(p, c));
                    }
                }
            }
        }
    }

    /// Un `<audio>`, `<video>` o `<source>` aparecio en el documento o cambio.
    pub fn added(&mut self, doc: &Document, n: NodeId, base: &Url) {
        let target = if is_media(doc, n) { Some(n) } else { doc.get(n).and_then(|x| x.parent()).filter(|p| is_media(doc, *p)) };
        if let Some(t) = target {
            self.with(doc, t, base, |e, m, _, _| e.sources_changed(m));
        }
    }

    /// Datos o cambios del `MediaSource` adjunto a `n`.
    pub fn media_source(&mut self, doc: &Document, n: NodeId, base: &Url, r: w::MseRequest) {
        let Some(m) = self.map.get_mut(&n).filter(|m| m.mse) else { return };
        let Some(player) = m.player else { return };
        match r {
            w::MseRequest::Duration(d) => {
                let t = if d.is_finite() { sillar_media::to_ticks(d) } else { -1 };
                (m.mse_duration, m.mse_seconds) = (t, d);
                self.with(doc, n, base, |e, mk, activated, clock| e.update(Update::Duration(d), mk, activated, clock));
            }
            w::MseRequest::Buffered(ranges) => {
                let ranges = ranges.iter().map(|r| (sillar_media::to_ticks(r.0), sillar_media::to_ticks(r.1))).collect();
                self.with(doc, n, base, |e, mk, activated, clock| e.update(Update::Buffered { ranges, done: false, suspended: false }, mk, activated, clock));
            }
            w::MseRequest::Gone => {
                let tracks = m.mse_tracks.clone();
                self.with(doc, n, base, |e, _, _, clock| e.abandon(clock));
                // El elemento sigue con su fuente: lo que era suyo lo suelta la siguiente carga.
                // Sin imagen, el reproductor se cierra ya; con ella se queda, para que se siga
                // viendo la ultima, pero sin las muestras.
                if tracks.iter().any(|t| t.1) {
                    for &(track, _) in &tracks {
                        self.orders.push(Order::Mse(player, w::MseRequest::Remove { track, start: i64::MIN, end: i64::MAX }));
                    }
                } else {
                    self.orders.push(Order::Release(player));
                }
            }
            w::MseRequest::Error(code, message) => {
                self.with(doc, n, base, |e, mk, activated, clock| e.update(Update::Error { code, message }, mk, activated, clock));
            }
            w::MseRequest::Tracks(tracks) => {
                // HAVE_METADATA en cuanto todos los `SourceBuffer` tienen pistas, sin esperar al
                // reproductor: como en Chrome, la pagina ve la duracion al acabar de anadir.
                let first = !std::mem::replace(&mut m.mse_meta, true);
                let video = tracks.iter().find(|t| t.video).map(|t| sillar_media::natural_size(t.a, t.b, t.par));
                let has_audio = tracks.iter().any(|t| !t.video);
                for t in &tracks {
                    if !m.mse_tracks.iter().any(|x| x.0 == t.id) {
                        m.mse_tracks.push((t.id, t.video));
                    }
                }
                let (duration, exact) = (m.mse_duration, m.mse_seconds);
                self.orders.push(Order::Mse(player, w::MseRequest::Tracks(tracks)));
                if first {
                    let (width, height) = video.unwrap_or((0, 0));
                    let u = Update::Metadata { duration, width, height, has_audio, has_video: video.is_some(), seekable: true };
                    self.with(doc, n, base, |e, mk, activated, clock| {
                        e.update(u, mk, activated, clock);
                        // La duracion exacta de la pagina, sin el redondeo de los metadatos.
                        e.update(Update::Duration(exact), mk, activated, clock);
                    });
                }
            }
            other => self.orders.push(Order::Mse(player, other)),
        }
    }

    /// Orden de un script. `false` si el valor no se admite.
    pub fn action(&mut self, doc: &Document, n: NodeId, base: &Url, a: w::MediaAction) -> bool {
        // El numero de un flujo no se usa: cualquiera distingue su fuente de "no hay objeto".
        let object = match a {
            w::MediaAction::Object(object) => Some((object, None)),
            w::MediaAction::Stream => Some((Some(0), Some(live::Live::default()))),
            _ => None,
        };
        if let Some((object, live)) = object {
            let Some(m) = self.entry(doc, n) else { return false };
            m.el.stream = live.is_some();
            (m.object, m.live) = (object, live);
        }
        self.with(doc, n, base, |e, mk, activated, clock| {
            match a {
                w::MediaAction::Preload => e.preload_changed(mk),
                // El objeto ya se anoto antes de leer el marcado.
                w::MediaAction::Load | w::MediaAction::Object(_) | w::MediaAction::Stream => e.load(clock),
                w::MediaAction::Source => e.source_changed(clock),
                w::MediaAction::Play { promise } => e.play(Some(promise), activated, clock),
                w::MediaAction::Pause => e.pause(clock),
                w::MediaAction::Seek(t) => e.seek(t, clock),
                w::MediaAction::Rate(r) => return e.set_rate(r, clock),
                w::MediaAction::DefaultRate(r) => return e.set_default_rate(r),
                w::MediaAction::Volume(v) => e.set_volume(v, e.muted, activated, clock),
                w::MediaAction::Muted(v) => e.set_volume(e.volume, v, activated, clock),
                w::MediaAction::PreservesPitch(on) => e.set_preserves_pitch(on),
            }
            true
        })
        .unwrap_or(true)
    }

    /// Orden del usuario a traves de los controles: siempre cuenta como gesto.
    pub fn user(&mut self, doc: &Document, n: NodeId, base: &Url, f: impl FnOnce(&mut Element, &Markup, Option<i64>)) {
        self.activated = true;
        self.with(doc, n, base, |e, m, _, clock| f(e, m, clock));
    }

    /// Abre o cierra (sin `open`, al reves) el menu de subtitulos de `n`; `true` si cambio.
    pub fn choosing(&mut self, n: NodeId, open: Option<bool>) -> bool {
        self.map.get_mut(&n).is_some_and(|m| {
            let was = m.choosing;
            m.choosing = open.unwrap_or(!was);
            if was != m.choosing {
                m.highlight = None;
            }
            was != m.choosing
        })
    }

    /// Senala la fila `row` del menu de subtitulos de `n`.
    pub fn highlight(&mut self, n: NodeId, row: u8) {
        if let Some(m) = self.map.get_mut(&n) {
            m.highlight = Some(row);
        }
    }

    /// Cierra los menus de subtitulos abiertos, salvo el de `except`; `true` si habia alguno.
    pub fn close_menus(&mut self, except: Option<NodeId>) -> bool {
        let mut any = false;
        for (&n, m) in &mut self.map {
            if Some(n) != except {
                any |= std::mem::take(&mut m.choosing);
            }
        }
        any
    }

    pub fn touch(&mut self, n: NodeId, at: Option<Instant>) -> bool {
        self.map.get_mut(&n).is_some_and(|m| std::mem::replace(&mut m.touched, at).is_none() == at.is_some())
    }

    pub fn state(&self, n: NodeId) -> Option<w::MediaState> {
        let m = self.map.get(&n)?;
        let e = &m.el;
        let (decoded_frames, dropped_frames) = m.control.as_ref().map_or((0, 0), Control::video_frames);
        let (decoded_audio_bytes, decoded_video_bytes) = m.control.as_ref().map_or((0, 0), Control::decoded_bytes);
        Some(w::MediaState {
            paused: e.paused,
            ended: e.ended,
            seeking: e.seeking,
            muted: e.muted,
            network: e.network as u8,
            ready: e.ready,
            current_time: m.time(),
            duration: e.duration,
            volume: e.volume,
            rate: e.rate,
            default_rate: e.default_rate,
            varies_pitch: e.varies_pitch,
            current_src: e.current_src.clone(),
            error: e.error.clone(),
            width: e.width,
            height: e.height,
            decoded_frames,
            dropped_frames,
            decoded_audio_bytes,
            decoded_video_bytes,
        })
    }

    pub fn ranges(&self, n: NodeId, kind: w::MediaRanges) -> Vec<(f64, f64)> {
        let Some(m) = self.map.get(&n) else { return Vec::new() };
        match kind {
            w::MediaRanges::Buffered => m.el.buffered.iter().collect(),
            w::MediaRanges::Played => m.el.played(m.clock()).iter().collect(),
            w::MediaRanges::Seekable => m.el.seekable().iter().collect(),
        }
    }

    /// Los fotogramas del reproductor actual se pueden leer desde la pagina: el navegador
    /// informo de que su respuesta no quedo opaca.
    pub fn origin_clean(&self, n: NodeId) -> bool {
        self.map.get(&n).is_some_and(|m| m.player.is_some() && m.clean == Some(true))
    }

    /// Tiene fotograma actual (`HAVE_CURRENT_DATA` o mas) y no es del mismo origen (o aun no se
    /// sabe): dibujarlo contamina el lienzo aunque el renderer no tenga ahora sus pixeles.
    pub fn tainted(&self, n: NodeId) -> bool {
        self.map.get(&n).is_some_and(|m| m.player.is_some() && m.el.ready >= 2 && m.clean != Some(true))
    }

    /// Reproductor cuyo fotograma esta en el proceso de GPU (no en la memoria compartida).
    pub fn gpu_player(&self, n: NodeId) -> Option<u32> {
        self.map.get(&n).filter(|m| m.gpu).and_then(|m| m.player)
    }

    /// Imagen actual del video para un hueco de ese ancho en pixeles.
    pub fn picture(&mut self, n: NodeId, width: f32) -> Option<Arc<Image>> {
        let m = self.map.get_mut(&n)?;
        m.show_new_frames();
        let Some((reader, control)) = m.frames.as_mut().zip(m.control.as_ref()) else { return m.picture.clone() };
        let (seq, l) = (control.frame_seq(), reader.layout());
        if seq == 0 {
            return m.picture.clone();
        }
        let half = width * 2.0 <= l.width as f32 && l.width >= 64 && l.height >= 64;
        if m.seen == Some((seq, half)) {
            return m.picture.clone();
        }
        let (w, h) = if half { (l.width / 2, l.height / 2) } else { (l.width, l.height) };
        let stride = w as usize * 4;
        let free = m.pool.iter().position(|p| (p.width, p.height) == (w, h) && Arc::strong_count(p) == 1);
        let mut image = match free {
            Some(i) => m.pool.swap_remove(i),
            None => Image::new(w, h, vec![0; stride * h as usize])?,
        };
        let done = Image::recycle(&mut image).and_then(|out| convert(reader, half, stride, out));
        let spent = if done.is_some() {
            m.seen = Some((seq, half));
            m.picture.replace(image)
        } else {
            // Se estaba escribiendo: se intenta de nuevo en el proximo fotograma.
            Some(image)
        };
        if let Some(s) = spent.filter(|s| (s.width, s.height) == (w, h)) {
            m.pool.truncate(POOL - 1);
            m.pool.push(s);
        }
        m.picture.clone()
    }

    /// Memoria aproximada de los fotogramas.
    pub fn memory(&self) -> usize {
        self.map.values().flat_map(|m| m.pool.iter().chain(&m.picture)).map(|i| i.data.len()).sum()
    }
}

impl Media {
    /// Memoria de fotogramas nueva. Si la de ahora tiene imagen, la nueva (la de otro tamano)
    /// espera: se sigue dibujando la de antes hasta que la nueva tenga la suya.
    fn new_frames(&mut self, new: Option<FrameReader<Mem>>) {
        if self.frames.as_ref().is_some_and(|f| f.peek().is_some()) {
            self.next = new;
        } else {
            (self.frames, self.next, self.seen) = (new, None, None);
        }
    }

    /// Pasa a la memoria nueva cuando ya tiene fotograma y su tamano natural es el que dice el
    /// elemento (su aviso ya llego) o el de la de antes: `videoWidth`, `drawImage` y
    /// `requestVideoFrameCallback` cambian a la vez.
    fn show_new_frames(&mut self) {
        let Some(size) = self.next.as_ref().and_then(FrameReader::natural) else { return };
        if size == (self.el.width, self.el.height) || self.frames.as_ref().and_then(FrameReader::natural) == Some(size) {
            (self.frames, self.seen) = (self.next.take(), None);
        }
    }

    /// Hay un tamano nuevo que aun no se ve.
    pub fn switching(&self) -> bool {
        !self.gpu && self.next.is_some()
    }

    /// Pixeles del fotograma que se ve: los de su memoria o, en la GPU, los que dice el control.
    pub fn frame_size(&self) -> Option<(u32, u32)> {
        match &self.frames {
            Some(f) if !self.gpu && f.peek().is_some() => Some((f.layout().width, f.layout().height)),
            _ => self.control.as_ref().and_then(Control::frame_size),
        }
    }
}

/// Convierte el fotograma publicado. `None` si no habia ninguno estable.
fn convert(reader: &mut FrameReader<Mem>, half: bool, stride: usize, out: &mut [u8]) -> Option<()> {
    let (matrix, full) = reader.peek()?;
    let conv = Converter::new(Matrix::from_code(matrix), full);
    let mut above: Vec<u8> = Vec::new();
    reader.read(|r, y, uv| {
        if !half {
            if let Some(o) = out.get_mut(r * stride..(r + 1) * stride) {
                conv.row(y, uv, o);
            }
        } else if r % 2 == 0 {
            above.clear();
            above.extend_from_slice(y);
        } else if let Some(o) = out.get_mut(r / 2 * stride..(r / 2 + 1) * stride) {
            conv.half_row(&above, y, uv, o);
        }
    })?;
    Some(())
}

/// Un elemento sin fuentes ni datos no tiene nada que controlar.
pub fn playable(e: &Element) -> bool {
    e.error.is_none() && !matches!(e.network, Network::Empty | Network::NoSource)
}
