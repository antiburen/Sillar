//! El almacen de imagenes de una pagina.
//!
//! De cada imagen se conservan los bytes recibidos; los pixeles se decodifican en otro hilo,
//! al tamano con el que se dibujan, la primera vez que hace falta pintarla, y se descartan al
//! superar el presupuesto empezando por las que llevan mas tiempo sin verse. Las animadas
//! tienen un hilo propio solo mientras son visibles.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod handoff;
mod offload;

pub use offload::Offload;

use handoff::Handoff;
use sillar_gfx::DisplayList;
use sillar_svg::pixels::{LIMITS, decode, looks_like_svg, rasterize, to_bitmap};
use sillar_svg::{self as svg, SvgSize};
use sillar_text::{FontDb, TextShaper};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError, channel, sync_channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Avisa al hilo de la pagina de que hay algo que recoger con [`Images::poll`].
pub type Waker = Arc<dyn Fn() + Send + Sync>;
/// Manda un trabajo a los hilos de quien usa el almacen.
pub type Spawn = fn(Box<dyn FnOnce() + Send>);

/// Imagenes distintas por documento.
pub const MAX_IMAGES: usize = 8192;
/// Bytes codificados de una imagen.
const MAX_IMAGE_BYTES: usize = 64 << 20;
/// Bytes codificados de todas las imagenes de la pagina.
const IMAGE_DATA_BUDGET: usize = 192 << 20;
/// Bytes de alfa que se guardan para las formas de `shape-outside`.
const ALPHA_BUDGET: usize = 16 << 20;
/// Lado maximo de ese alfa.
const ALPHA_SIDE: u32 = 2048;
/// Bytes de pixeles decodificados de la pagina. Se descartan primero las que no se ven.
const IMAGE_PIXEL_BUDGET: usize = 96 << 20;
/// Lo que se conserva sin que se vea, para no rehacerlo al volver: pixeles de imagenes fuera de la vista y
/// bytes de las sueltas (las que ya no usa ningun elemento). Lo comparten los documentos del proceso.
const IMAGE_IDLE_BUDGET: usize = 48 << 20;
/// Animaciones de imagen que corren a la vez.
const MAX_PLAYERS: usize = 8;

/// Retardo de los fotogramas que piden 10 ms o menos, como en los demas navegadores.
const DEFAULT_DELAY: Duration = Duration::from_millis(100);

/// Una imagen suelta que nadie vuelve a usar en tanto se descarta, cuando la pagina haga otra cosa.
const LOOSE_LIFE: Duration = Duration::from_secs(30);

/// Lo que un documento conserva sin que se vea aunque los demas llenen [`IMAGE_IDLE_BUDGET`].
const IDLE_FLOOR: usize = 16 << 20;

/// Lo que conservan sin que se vea todos los documentos del proceso.
fn process_idle() -> Arc<AtomicUsize> {
    static IDLE: OnceLock<Arc<AtomicUsize>> = OnceLock::new();
    IDLE.get_or_init(Arc::default).clone()
}

type Bitmap = Arc<sillar_gfx::Image>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Loading,
    Ready,
    Failed,
}

/// La clave de una imagen: su URL y, si se pide con CORS, el modo. Una respuesta pedida sin CORS no
/// sirve a quien la pide con el (mancharia su lienzo aunque el servidor lo permita), ni al reves (quien la
/// pide sin CORS de otro origen leeria sus pixeles). El separador no sale en ninguna URL: al leerlas se
/// quitan los saltos de linea.
pub fn image_key(url: &str, crossorigin: Option<&str>) -> Rc<str> {
    match crossorigin {
        None => url.into(),
        Some(c) if c.trim_ascii().eq_ignore_ascii_case("use-credentials") => format!("{url}\nc").into(),
        Some(_) => format!("{url}\na").into(),
    }
}

/// La URL de una clave de [`image_key`] y el `crossorigin` con que se pide.
pub fn key_request(key: &str) -> (&str, Option<&'static str>) {
    match key.split_once('\n') {
        None => (key, None),
        Some((url, "c")) => (url, Some("use-credentials")),
        Some((url, _)) => (url, Some("anonymous")),
    }
}

/// El alfa de una imagen: ancho, alto y una fila detras de otra.
pub type Alpha = (u32, u32, Arc<[u8]>);

/// Pixeles encargados a otro hilo.
type Order = Arc<Handoff<Bitmap>>;

/// Trabajo terminado en otro hilo.
enum Done {
    Pixels { url: String, size: (u32, u32), order: Order },
    Svg { url: String, doc: Option<(SvgSize, DisplayList)> },
}

struct Player {
    frames: Receiver<(Bitmap, Duration)>,
    due: Instant,
    /// Ancho y alto pedidos, que el hilo consulta en cada fotograma.
    size: Arc<AtomicU64>,
    over: bool,
}

struct Entry {
    status: Status,
    buf: Vec<u8>,
    data: Arc<[u8]>,
    size: Option<SvgSize>,
    vector: Option<Arc<DisplayList>>,
    is_svg: bool,
    animated: bool,
    bitmap: Option<Bitmap>,
    /// SVG rasterizado a su tamano natural para `drawImage` (aparte del de la pantalla, que
    /// tiene el tamano con que se ve).
    natural_svg: Option<Bitmap>,
    /// Tamano para el que se pidio `bitmap`.
    made_for: (u32, u32),
    /// El tamano que se esta decodificando en otro hilo, y su encargo.
    pending: Option<((u32, u32), Order)>,
    /// Los datos no se pueden decodificar.
    broken: bool,
    player: Option<Player>,
    seen: u64,
    /// El mayor tamano pedido en el fotograma `seen` y en el anterior a el.
    asked: (u32, u32),
    asked_before: (u32, u32),
    held: bool,
    /// Desde cuando no la usa ningun elemento ni ningun estilo.
    loose: Option<Instant>,
    /// La respuesta pide no guardarla: no se conserva suelta.
    single_use: bool,
    /// La respuesta fue opaca (otro origen sin CORS) o aun no se sabe: sus pixeles ensucian
    /// un lienzo.
    opaque: bool,
    /// El ultimo alfa que pidio una forma (`shape-outside`).
    alpha: Option<Alpha>,
}

impl Entry {
    /// Apunta un tamano pedido en el fotograma `frame` y devuelve el que hay que tener: el mayor
    /// de lo pedido en este y en el anterior. Una imagen que se ve a dos tamanos a la vez se
    /// decodifica para el grande; si no, cada peticion deshaceria la copia de la otra.
    fn ask(&mut self, frame: u64, size: (u32, u32)) -> (u32, u32) {
        if self.seen != frame {
            self.asked_before = if self.seen + 1 == frame { self.asked } else { (0, 0) };
            self.asked = (0, 0);
            self.seen = frame;
        }
        self.asked = (self.asked.0.max(size.0), self.asked.1.max(size.1));
        (self.asked.0.max(self.asked_before.0), self.asked.1.max(self.asked_before.1))
    }
}

/// `a` reducido a `w` por `h` (si es menor), tomando el pixel del centro de cada hueco.
fn shrink(a: &Alpha, w: u32, h: u32) -> Alpha {
    let (sw, sh, data) = a;
    let (w, h) = (w.clamp(1, (*sw).max(1)), h.clamp(1, (*sh).max(1)));
    if (w, h) == (*sw, *sh) {
        return a.clone();
    }
    let at = |i: u32, to: u32, from: u32| ((u64::from(i) * 2 + 1) * u64::from(from) / (u64::from(to) * 2)) as usize;
    let out = (0..h).flat_map(|y| {
        let row = at(y, h, *sh) * *sw as usize;
        (0..w).map(move |x| data[row + at(x, w, *sw)])
    });
    (w, h, out.collect())
}

pub struct Images {
    entries: HashMap<Rc<str>, Entry>,
    frame: u64,
    data_bytes: usize,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    waker: Waker,
    spawn: Spawn,
    alive: Arc<AtomicBool>,
    fonts: Arc<FontDb>,
    visible: bool,
    /// Imagenes que han pasado a estar listas.
    pub ready: u64,
    /// Lo que no se ve en todos los documentos (ver [`process_idle`]) y la parte de este, ya sumada.
    idle: Arc<AtomicUsize>,
    reported: usize,
    /// Cuando caduca la suelta mas antigua.
    expiry: Option<Instant>,
}

/// Novedades tras [`Images::poll`].
#[derive(Default)]
pub struct News {
    /// Imagenes cuyo estado o tamano natural cambio.
    pub sizes: Vec<Rc<str>>,
    pub redraw: bool,
}

impl Drop for Images {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
        self.idle.fetch_sub(self.reported, Ordering::Relaxed);
    }
}

impl Images {
    /// `spawn` decodifica fuera del hilo de la pagina y `waker` avisa de que ya esta.
    pub fn new(fonts: Arc<FontDb>, waker: Waker, spawn: Spawn, visible: bool) -> Self {
        let (tx, rx) = channel();
        Self {
            entries: HashMap::new(),
            frame: 0,
            data_bytes: 0,
            tx,
            rx,
            waker,
            spawn,
            alive: Arc::new(AtomicBool::new(true)),
            fonts,
            visible,
            ready: 0,
            idle: process_idle(),
            reported: 0,
            expiry: None,
        }
    }

    /// La usa un estilo: se conserva aunque ningun elemento la tenga.
    pub fn hold(&mut self, url: &str) {
        if let Some(e) = self.entries.get_mut(url) {
            e.held = true;
        }
    }

    /// Las que no estan en `used` ni las usa un estilo quedan sueltas: se conservan un rato, dentro de lo que
    /// se guarda sin verse, por si la pagina las vuelve a poner. Las que aun se descargan siguen: su peticion
    /// esta en curso. No se guarda suelta una que no se pueda volver a usar ni una que no sea una imagen fija.
    pub fn keep(&mut self, used: &HashSet<Rc<str>>, now: Instant) {
        let visible = self.visible;
        let mut freed = 0;
        self.entries.retain(|k, e| {
            if e.held || e.status == Status::Loading || e.pending.is_some() || used.contains(k) {
                e.loose = None;
                return true;
            }
            let stay = visible && !e.single_use && e.status == Status::Ready && !e.broken && !e.is_svg && !e.animated;
            if stay {
                e.loose.get_or_insert(now);
            } else {
                freed += e.data.len() + e.buf.len();
            }
            stay
        });
        self.data_bytes = self.data_bytes.saturating_sub(freed);
        self.trim_idle(Some(now));
    }

    /// Descarta lo caducado. Se llama cuando la pagina ya esta haciendo algo: nada se despierta para ello.
    pub fn expire(&mut self, now: Instant) {
        if self.expiry.is_some_and(|t| now >= t) {
            self.trim_idle(Some(now));
        }
    }

    /// Descarta las sueltas cuyo momento de quedar sueltas cumple `old`.
    fn drop_loose(&mut self, old: impl Fn(Instant) -> bool) {
        let mut freed = 0;
        self.entries.retain(|_, e| {
            let go = e.loose.is_some_and(&old);
            if go {
                freed += e.data.len();
            }
            !go
        });
        self.data_bytes = self.data_bytes.saturating_sub(freed);
    }

    /// Deja lo que no se ve dentro de su margen: primero sueltan sus pixeles las que llevan mas sin usarse y
    /// despues se descartan enteras las sueltas, en el mismo orden. Con `now`, ademas caducan las viejas.
    fn trim_idle(&mut self, now: Option<Instant>) {
        if let Some(now) = now {
            self.drop_loose(|since| now.saturating_duration_since(since) >= LOOSE_LIFE);
        }
        let frame = self.frame;
        let mut used = self.pixel_bytes();
        let seen: usize = self.entries.values().filter(|e| e.seen >= frame).filter_map(|e| e.bitmap.as_ref()).map(|b| b.bytes()).sum();
        let mut idle = used - seen + self.entries.values().filter(|e| e.loose.is_some()).map(|e| e.data.len()).sum::<usize>();
        let others = self.idle.load(Ordering::Relaxed).saturating_sub(self.reported);
        let allowed = IMAGE_IDLE_BUDGET.saturating_sub(others).max(IDLE_FLOOR);
        if used > IMAGE_PIXEL_BUDGET || idle > allowed {
            let mut unseen: Vec<(u64, Rc<str>)> = self
                .entries
                .iter()
                .filter(|(_, e)| (e.bitmap.is_some() || e.natural_svg.is_some()) && e.seen < frame)
                .map(|(k, e)| (e.seen, k.clone()))
                .collect();
            unseen.sort_unstable();
            for (_, k) in unseen {
                if used <= IMAGE_PIXEL_BUDGET * 3 / 4 && idle <= allowed * 3 / 4 {
                    break;
                }
                if let Some(e) = self.entries.get_mut(&k) {
                    for b in [e.bitmap.take(), e.natural_svg.take()].into_iter().flatten() {
                        used = used.saturating_sub(b.bytes());
                        idle = idle.saturating_sub(b.bytes());
                    }
                }
            }
            if idle > allowed {
                let mut loose: Vec<(Instant, u64, Rc<str>)> = self.entries.iter().filter_map(|(k, e)| Some((e.loose?, e.seen, k.clone()))).collect();
                loose.sort_unstable();
                for (_, _, k) in loose {
                    if idle <= allowed * 3 / 4 {
                        break;
                    }
                    if let Some(e) = self.entries.remove(&k) {
                        idle = idle.saturating_sub(e.data.len());
                        self.data_bytes = self.data_bytes.saturating_sub(e.data.len());
                    }
                }
            }
        }
        if idle >= self.reported {
            self.idle.fetch_add(idle - self.reported, Ordering::Relaxed);
        } else {
            self.idle.fetch_sub(self.reported - idle, Ordering::Relaxed);
        }
        self.reported = idle;
        self.expiry = self.entries.values().filter_map(|e| e.loose).min().map(|t| t + LOOSE_LIFE);
    }

    #[allow(clippy::len_without_is_empty, reason = "solo se cuenta")]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Memoria de una imagen.
    pub fn bytes_of(&self, url: &str) -> usize {
        self.entries.get(url).map_or(0, |e| e.data.len() + e.bitmap.as_ref().map_or(0, |b| b.bytes()))
    }

    /// Registra una imagen. Devuelve `true` si es nueva y hay que pedirla. Con `retry`, una que
    /// fallo se vuelve a pedir.
    pub fn add(&mut self, url: &Rc<str>, retry: bool) -> bool {
        if retry && self.entries.get(url).is_some_and(|e| e.status == Status::Failed && !e.held) {
            self.entries.remove(url);
        }
        if let Some(e) = self.entries.get_mut(url) {
            // Vuelve a usarse: deja de estar suelta.
            e.loose = None;
            return false;
        }
        // Las sueltas no le quitan el sitio a una nueva.
        if self.entries.len() >= MAX_IMAGES {
            self.drop_loose(|_| true);
            if self.entries.len() >= MAX_IMAGES {
                return false;
            }
        }
        self.entries.insert(
            url.clone(),
            Entry {
                status: Status::Loading,
                buf: Vec::new(),
                data: Arc::new([]),
                size: None,
                vector: None,
                is_svg: false,
                animated: false,
                bitmap: None,
                natural_svg: None,
                made_for: (0, 0),
                pending: None,
                broken: false,
                player: None,
                seen: 0,
                asked: (0, 0),
                asked_before: (0, 0),
                held: false,
                loose: None,
                single_use: false,
                opaque: true,
                alpha: None,
            },
        );
        true
    }

    pub fn contains(&self, url: &str) -> bool {
        self.entries.contains_key(url)
    }

    /// Estado y tamano natural en px de imagen.
    pub fn info(&self, url: &str) -> Option<(Status, Option<SvgSize>)> {
        self.entries.get(url).map(|e| (e.status, e.size))
    }

    /// Tipo de la respuesta que trae la imagen.
    pub fn set_opaque(&mut self, url: &str, opaque: bool) {
        if let Some(e) = self.entries.get_mut(url).filter(|e| e.status == Status::Loading) {
            e.opaque = opaque;
        }
    }

    /// La respuesta que trae la imagen pide no guardarla.
    pub fn set_single_use(&mut self, url: &str) {
        if let Some(e) = self.entries.get_mut(url).filter(|e| e.status == Status::Loading) {
            e.single_use = true;
        }
    }

    /// Sus pixeles se pueden leer desde la pagina (respuesta del propio origen o con CORS).
    pub fn origin_clean(&self, url: &str) -> bool {
        self.entries.get(url).is_some_and(|e| !e.opaque)
    }

    /// El alfa de una imagen que la pagina puede leer, para estirarlo a `w` por `h`: nunca mas
    /// grande que eso ni que la propia imagen. La imagen se decodifica una vez, en el acto, con
    /// [`ALPHA_SIDE`] de lado como mucho; un SVG, a cada tamano que se pide.
    pub fn alpha(&mut self, url: &str, w: u32, h: u32) -> Option<Alpha> {
        let held: usize = self.entries.values().filter_map(|e| e.alpha.as_ref()).map(|a| a.2.len()).sum();
        let e = self.entries.get_mut(url).filter(|e| e.status == Status::Ready && !e.broken && !e.opaque)?;
        let (nw, nh) = e.size?.concrete();
        let natural = (nw.round().clamp(1.0, 32768.0) as u32, nh.round().clamp(1.0, 32768.0) as u32);
        let size = if e.is_svg { (w.clamp(1, ALPHA_SIDE), h.clamp(1, ALPHA_SIDE)) } else { (natural.0.min(ALPHA_SIDE), natural.1.min(ALPHA_SIDE)) };
        if let Some(a) = e.alpha.as_ref().filter(|a| (a.0, a.1) == size) {
            return Some(shrink(a, w, h));
        }
        let image = match &e.vector {
            Some(v) => rasterize(v, (nw, nh), size),
            None => {
                let image = decode(&e.data, natural, size);
                e.broken = image.is_none();
                image
            }
        }?;
        let alpha: Arc<[u8]> = image.data.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        let full = (image.width, image.height, alpha);
        let out = shrink(&full, w, h);
        // Lo que no cabe en el presupuesto se rehace cada vez.
        e.alpha = (held + full.2.len() <= ALPHA_BUDGET).then_some(full);
        Some(out)
    }

    /// Anade datos. Devuelve `true` si con ellos se conoce por fin el tamano.
    pub fn receive(&mut self, url: &str, data: &[u8]) -> bool {
        // Antes que dejar sin sitio a una que llega, se van las sueltas.
        if self.data_bytes + data.len() > IMAGE_DATA_BUDGET {
            self.drop_loose(|_| true);
        }
        let Some(e) = self.entries.get_mut(url).filter(|e| e.status == Status::Loading) else { return false };
        if e.buf.len() + data.len() > MAX_IMAGE_BYTES || self.data_bytes + data.len() > IMAGE_DATA_BUDGET {
            self.fail(url);
            return true;
        }
        self.data_bytes += data.len();
        e.buf.extend_from_slice(data);
        if e.size.is_none()
            && let Ok(i) = sillar_image::read_info(&e.buf)
        {
            e.size = Some(natural(i.width, i.height));
            return true;
        }
        false
    }

    fn fail(&mut self, url: &str) {
        if let Some(e) = self.entries.get_mut(url) {
            self.data_bytes = self.data_bytes.saturating_sub(e.buf.len() + e.data.len());
            e.buf = Vec::new();
            e.data = Arc::new([]);
            e.status = Status::Failed;
        }
    }

    /// Fin de la descarga. `svg` indica que el servidor lo declara como tal.
    pub fn finish(&mut self, url: &Rc<str>, ok: bool, svg: bool) {
        let Some(e) = self.entries.get_mut(url).filter(|e| e.status == Status::Loading) else { return };
        if !ok {
            return self.fail(url);
        }
        e.data = std::mem::take(&mut e.buf).into();
        match sillar_image::read_info(&e.data) {
            Ok(i) => {
                e.size = Some(natural(i.width, i.height));
                e.animated = i.animated;
                e.status = Status::Ready;
                self.ready += 1;
            }
            Err(_) if svg || looks_like_svg(&e.data) => {
                e.is_svg = true;
                let (data, fonts, name) = (e.data.clone(), self.fonts.clone(), url.to_string());
                self.run(move || {
                    let shaper = TextShaper::new(fonts, 256 << 10);
                    let doc = svg::load(&data, &shaper).map(|s| (s.size, s.list));
                    Done::Svg { url: name, doc }
                });
            }
            Err(_) => self.fail(url),
        }
    }

    fn run(&self, job: impl FnOnce() -> Done + Send + 'static) {
        let (tx, waker, alive) = (self.tx.clone(), self.waker.clone(), self.alive.clone());
        (self.spawn)(Box::new(move || {
            if alive.load(Ordering::Relaxed) && tx.send(job()).is_ok() {
                waker();
            }
        }));
    }

    /// Hay pixeles encargados a otro hilo que aun no han llegado (tambien el primer fotograma de
    /// una animacion que ya se reproduce).
    pub fn decoding(&self) -> bool {
        self.entries.values().any(|e| e.pending.is_some() || e.player.as_ref().is_some_and(|p| !p.over) && e.bitmap.is_none())
    }

    /// Alguna imagen espera a que otro hilo termine de analizarla.
    pub fn analyzing(&self) -> bool {
        self.entries.values().any(|e| e.is_svg && e.status == Status::Loading)
    }

    /// Pixeles para dibujar la imagen entera con `w` x `h` pixeles fisicos. Si aun no los hay
    /// los encarga, y mientras tanto devuelve los anteriores.
    pub fn bitmap(&mut self, url: &str, w: f32, h: f32) -> Option<Bitmap> {
        let used = self.pixel_bytes();
        let frame = self.frame;
        let e = self.entries.get_mut(url)?;
        if e.status != Status::Ready || e.broken {
            return None;
        }
        let (nw, nh) = e.size?.concrete();
        let want = if e.is_svg {
            let k = (4096.0 / w.max(h).max(1.0)).min(1.0);
            (w * k, h * k)
        } else if w >= nw || h >= nh {
            (nw, nh)
        } else {
            (w, h)
        };
        let pixels = |v: f32| v.round().clamp(1.0, 32768.0) as u32;
        let mut size = e.ask(frame, (pixels(want.0), pixels(want.1)));
        // Si lo visible no cabe en el presupuesto, se decodifica con la mitad de detalle.
        if used > IMAGE_PIXEL_BUDGET && e.bitmap.is_none() {
            size = ((size.0 / 2).max(1), (size.1 / 2).max(1));
        }
        if e.animated {
            if self.visible {
                self.play(url, size);
            }
            return self.entries.get(url)?.bitmap.clone();
        }
        // Una copia algo mayor sirve: evita rehacerla en cada paso de una animacion de tamano.
        let have = e.made_for;
        let enough = e.bitmap.is_some() && (have == size || (have.0 >= size.0 && have.1 >= size.1 && have.0 <= size.0.saturating_mul(2) && !e.is_svg));
        if !enough && e.pending.is_none() {
            let order = Order::default();
            e.pending = Some((size, order.clone()));
            let name = url.to_string();
            if let Some(v) = e.vector.clone() {
                self.run(move || {
                    order.run(|| rasterize(&v, (nw, nh), size));
                    Done::Pixels { url: name, size, order }
                });
            } else {
                let data = e.data.clone();
                self.run(move || {
                    order.run(|| decode(&data, (nw as u32, nh as u32), size));
                    Done::Pixels { url: name, size, order }
                });
            }
        }
        self.entries.get(url)?.bitmap.clone()
    }

    /// Pixeles de la imagen a su tamano natural (`drawImage`): si aun no los hay, se decodifican
    /// en el acto y se guardan para la pagina.
    pub fn natural_bitmap(&mut self, url: &str) -> Option<Bitmap> {
        let e = self.entries.get_mut(url)?;
        if e.status != Status::Ready || e.broken {
            return None;
        }
        if e.is_svg {
            // Como en Chrome: a su tamano natural, aunque no este en la pagina (`new Image()`).
            if let Some(b) = &e.natural_svg {
                return Some(b.clone());
            }
            let (v, (nw, nh)) = (e.vector.clone()?, e.size?.concrete());
            let k = (4096.0 / nw.max(nh).max(1.0)).min(1.0);
            let size = ((nw * k).round().clamp(1.0, 32768.0) as u32, (nh * k).round().clamp(1.0, 32768.0) as u32);
            let b = rasterize(&v, (nw, nh), size)?;
            e.natural_svg = Some(b.clone());
            return Some(b);
        }
        let (nw, nh) = e.size?.concrete();
        let size = (nw.round().clamp(1.0, 32768.0) as u32, nh.round().clamp(1.0, 32768.0) as u32);
        // Cuenta como pedida: que la pantalla no la reduzca entre dos `drawImage`.
        e.ask(self.frame, size);
        if let Some(b) = &e.bitmap
            && (b.width, b.height) == size
        {
            return Some(b.clone());
        }
        if e.animated {
            return e.bitmap.clone();
        }
        // Si otro hilo ya lo decodifica a este tamano, no se repite: se espera o, si no ha empezado, se hace aqui.
        if e.pending.as_ref().is_some_and(|p| p.0 == size)
            && let Some((_, order)) = e.pending.take()
            && let Some(done) = order.claim()
        {
            e.broken = done.is_none();
            e.bitmap = done;
            e.made_for = size;
            return e.bitmap.clone();
        }
        let b = decode(&e.data, size, size)?;
        e.bitmap = Some(b.clone());
        e.made_for = size;
        Some(b)
    }

    /// Lo que hay que decodificar en otro hilo para que `url` este a su tamano natural
    /// (`img.decode()`). `None`: nada, o es de las que no se decodifican asi.
    pub fn natural_job(&self, url: &str) -> Option<impl FnOnce() -> Option<Bitmap> + Send + use<>> {
        let e = self.entries.get(url).filter(|e| e.status == Status::Ready && !e.broken && !e.is_svg && !e.animated)?;
        let (nw, nh) = e.size?.concrete();
        let size = (nw.round().clamp(1.0, 32768.0) as u32, nh.round().clamp(1.0, 32768.0) as u32);
        if e.bitmap.as_ref().is_some_and(|b| (b.width, b.height) == size) {
            return None;
        }
        let data = e.data.clone();
        Some(move || decode(&data, size, size))
    }

    /// Guarda lo que dio [`Images::natural_job`], como si lo hubiera pedido `drawImage`.
    pub fn keep_natural(&mut self, url: &str, bitmap: Bitmap) {
        let frame = self.frame;
        let Some(e) = self.entries.get_mut(url).filter(|e| e.status == Status::Ready && !e.broken) else { return };
        let size = (bitmap.width, bitmap.height);
        e.ask(frame, size);
        // Lo que se estuviera decodificando para pintar ya no hace falta.
        e.pending = None;
        e.made_for = size;
        e.bitmap = Some(bitmap);
    }

    fn play(&mut self, url: &str, size: (u32, u32)) {
        let playing = self.entries.values().filter(|e| e.player.is_some()).count();
        let waker = self.waker.clone();
        let Some(e) = self.entries.get_mut(url) else { return };
        let packed = u64::from(size.0) << 32 | u64::from(size.1);
        if let Some(p) = &e.player {
            p.size.store(packed, Ordering::Relaxed);
            return;
        }
        if playing >= MAX_PLAYERS && e.bitmap.is_some() {
            return;
        }
        let shared = Arc::new(AtomicU64::new(packed));
        let (tx, frames) = sync_channel(1);
        let (data, target) = (e.data.clone(), shared.clone());
        let spawned = std::thread::Builder::new().name("sillar-anim".into()).stack_size(1 << 20).spawn(move || animate(&data, &target, &tx, &waker));
        if spawned.is_ok() {
            e.player = Some(Player { frames, due: Instant::now(), size: shared, over: false });
        }
    }

    /// Empieza un fotograma: lo que no se pida hasta [`Self::end_frame`] no se ve.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
    }

    /// Detiene las animaciones que no se ven y descarta pixeles hasta caber en el presupuesto.
    pub fn end_frame(&mut self) {
        let frame = self.frame;
        for e in self.entries.values_mut() {
            if e.seen < frame {
                e.player = None;
            }
        }
        self.trim_idle(None);
    }

    /// Con la pagina oculta no hay animaciones, pixeles ni sueltas.
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if !visible {
            for e in self.entries.values_mut() {
                e.player = None;
                e.bitmap = None;
                e.natural_svg = None;
            }
            self.drop_loose(|_| true);
            self.trim_idle(None);
        }
    }

    /// Recoge lo que terminaron los otros hilos y avanza las animaciones.
    pub fn poll(&mut self, now: Instant) -> News {
        let mut news = News::default();
        while let Ok(d) = self.rx.try_recv() {
            match d {
                Done::Pixels { url, size, order } => {
                    let visible = self.visible;
                    let Some(e) = self.entries.get_mut(&*url) else { continue };
                    // Aunque se lo haya llevado `drawImage`, la pantalla aun no lo muestra.
                    news.redraw = true;
                    if !e.pending.as_ref().is_some_and(|p| Arc::ptr_eq(&p.1, &order)) {
                        continue;
                    }
                    e.pending = None;
                    let Some(image) = order.claim() else { continue };
                    e.broken = image.is_none();
                    if visible {
                        e.bitmap = image;
                        e.made_for = size;
                    }
                }
                Done::Svg { url, doc } => {
                    let Some((key, e)) = self.entries.get_key_value(&*url).map(|(k, _)| k.clone()).and_then(|k| Some((k.clone(), self.entries.get_mut(&k)?)))
                    else {
                        continue;
                    };
                    match doc {
                        Some((size, list)) => {
                            e.size = Some(size);
                            e.vector = Some(Arc::new(list));
                            e.status = Status::Ready;
                            self.ready += 1;
                            self.data_bytes = self.data_bytes.saturating_sub(e.data.len());
                            e.data = Arc::new([]);
                        }
                        None => self.fail(&key),
                    }
                    news.sizes.push(key);
                }
            }
        }
        for e in self.entries.values_mut() {
            let Some(p) = e.player.as_mut().filter(|p| !p.over && p.due <= now) else { continue };
            match p.frames.try_recv() {
                Ok((image, delay)) => {
                    e.bitmap = Some(image);
                    p.due = now + delay;
                    news.redraw = true;
                }
                Err(TryRecvError::Disconnected) => p.over = true,
                Err(TryRecvError::Empty) => {}
            }
        }
        news
    }

    /// Cuando toca el siguiente fotograma de alguna animacion.
    pub fn next_due(&self, now: Instant) -> Option<Instant> {
        // Si ya vencio, el hilo avisara al tener el fotograma.
        self.entries.values().filter_map(|e| e.player.as_ref()).filter(|p| !p.over && p.due > now).map(|p| p.due).min()
    }

    fn pixel_bytes(&self) -> usize {
        self.entries.values().flat_map(|e| e.bitmap.iter().chain(e.natural_svg.iter())).map(|b| b.bytes()).sum()
    }

    pub fn memory(&self) -> usize {
        self.data_bytes + self.pixel_bytes()
    }
}

fn natural(w: u32, h: u32) -> SvgSize {
    SvgSize { width: Some(w as f32), height: Some(h as f32), ratio: None }
}

/// Hilo de una imagen animada. Termina cuando la pagina deja de escuchar.
fn animate(data: &[u8], size: &AtomicU64, tx: &SyncSender<(Bitmap, Duration)>, waker: &Waker) {
    let Ok(mut a) = sillar_image::Animation::new(data, &LIMITS) else { return };
    let mut pass = 0;
    loop {
        let mut frames = 0u32;
        while let Ok(Some(f)) = a.next_frame() {
            frames += 1;
            let s = size.load(Ordering::Relaxed);
            let Some(b) = to_bitmap(f.rgba, (f.width, f.height), ((s >> 32) as u32, s as u32)) else { return };
            let delay = if f.delay_ms <= 10 { DEFAULT_DELAY } else { Duration::from_millis(u64::from(f.delay_ms)) };
            if tx.send((b, delay)).is_err() {
                return;
            }
            waker();
        }
        pass += 1;
        // Despues de la pasada: un GIF puede decir cuantas veces se repite detras de sus primeros
        // cuadros, y antes de leerlo cuenta como una.
        let loops = a.loop_count();
        if frames < 2 || (loops != 0 && pass >= loops) {
            return;
        }
        a.rewind();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_image::PixelFormat;

    fn spawn(job: Box<dyn FnOnce() + Send>) {
        std::thread::spawn(job);
    }

    fn store() -> Images {
        let mut images = Images::new(Arc::new(FontDb::system(1 << 20)), Arc::new(|| {}), spawn, true);
        // Su propio margen: las demas pruebas del proceso no cuentan.
        images.idle = Arc::default();
        images
    }

    /// Una imagen ya cargada, de `side` x `side` y con `bytes` bytes comprimidos como poco.
    fn ready(images: &mut Images, name: &str, side: u32, bytes: usize) -> Rc<str> {
        let key: Rc<str> = name.into();
        images.add(&key, false);
        let mut data = sillar_image::encode_png(side, side, &vec![0; (side * side * 4) as usize], PixelFormat::Straight).unwrap();
        // Lo que sigue al final no se mira.
        data.resize(data.len().max(bytes), 0);
        images.receive(&key, &data);
        images.finish(&key, true, false);
        key
    }

    fn keep(images: &mut Images, used: &[&Rc<str>], now: Instant) {
        images.keep(&used.iter().map(|k| (*k).clone()).collect(), now);
    }

    /// Cuantos cuadros entrega el hilo de una animacion, mirando como mucho 40.
    fn delivered(data: Vec<u8>) -> usize {
        let (tx, frames) = sync_channel(1);
        let waker: Waker = Arc::new(|| {});
        let thread = std::thread::spawn(move || animate(&data, &AtomicU64::new(1 << 32 | 1), &tx, &waker));
        let seen = frames.iter().take(40).count();
        drop(frames);
        thread.join().unwrap();
        seen
    }

    /// Un GIF de dos cuadros de 1 x 1. `repeat` es la extension NETSCAPE, con las repeticiones que
    /// pide y si va detras del primer cuadro.
    fn gif(repeat: Option<(u16, bool)>) -> Vec<u8> {
        let mut data = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff".to_vec();
        let extension = |data: &mut Vec<u8>, late: bool| {
            if let Some((n, _)) = repeat.filter(|r| r.1 == late) {
                data.extend_from_slice(b"\x21\xff\x0bNETSCAPE2.0\x03\x01");
                data.extend_from_slice(&n.to_le_bytes());
                data.push(0);
            }
        };
        extension(&mut data, false);
        for pixel in [0x44, 0x4c] {
            data.extend_from_slice(b"\x21\xf9\x04\0\x02\0\0\0\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02");
            data.extend_from_slice(&[pixel, 1, 0]);
            if pixel == 0x44 {
                extension(&mut data, true);
            }
        }
        data.push(0x3b);
        data
    }

    #[test]
    fn a_gif_repeats_as_many_times_as_it_asks_wherever_it_says_so() {
        // Sin la extension, una vuelta; con N, la primera y N mas; con 0, sin fin. Como Chrome.
        assert_eq!(delivered(gif(None)), 2);
        for late in [false, true] {
            assert_eq!(delivered(gif(Some((1, late)))), 4, "detras del primer cuadro: {late}");
            assert_eq!(delivered(gif(Some((3, late)))), 8, "detras del primer cuadro: {late}");
            assert_eq!(delivered(gif(Some((0, late)))), 40, "detras del primer cuadro: {late}");
        }
    }

    /// El CRC de un bloque PNG.
    fn crc(data: &[u8]) -> u32 {
        !data.iter().fold(!0u32, |c, &b| (0..8).fold(c ^ u32::from(b), |c, _| (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())))
    }

    /// Una imagen de las pruebas de sillar-image.
    fn sample(name: &str) -> Vec<u8> {
        std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../image/tests/data").join(name)).expect("esta en sillar-image")
    }

    #[test]
    fn animated_png_and_webp_play_as_many_times_as_they_say() {
        // Los dos de tres cuadros; aqui N es el total de vueltas y 0, sin fin. Como Chrome.
        for plays in [0u8, 1, 2] {
            let expected = if plays == 0 { 40 } else { usize::from(plays) * 3 };
            let mut png = sample("apng.png");
            let at = png.windows(4).position(|w| w == b"acTL").unwrap();
            png[at + 8..at + 12].copy_from_slice(&u32::from(plays).to_be_bytes());
            let sum = crc(&png[at..at + 12]);
            png[at + 12..at + 16].copy_from_slice(&sum.to_be_bytes());
            assert_eq!(delivered(png), expected, "APNG con {plays}");
            let mut webp = sample("webp_anim.webp");
            let at = webp.windows(4).position(|w| w == b"ANIM").unwrap();
            webp[at + 12..at + 14].copy_from_slice(&[plays, 0]);
            assert_eq!(delivered(webp), expected, "WebP con {plays}");
        }
    }

    #[test]
    fn loose_images_expire_unless_used_again() {
        let mut images = store();
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let a = ready(&mut images, "a", 4, 0);
        // Vuelta a pedir antes del siguiente barrido: ya no esta suelta y no caduca.
        keep(&mut images, &[], at(0));
        assert!(!images.add(&a, false));
        images.expire(at(30));
        assert!(images.contains(&a));
        keep(&mut images, &[], at(0));
        images.expire(at(29));
        assert!(images.contains(&a));
        // Alguien la vuelve a usar: el plazo empieza otra vez cuando la deje.
        keep(&mut images, &[&a], at(29));
        images.expire(at(100));
        assert!(images.contains(&a));
        keep(&mut images, &[], at(100));
        images.expire(at(129));
        assert!(images.contains(&a));
        images.expire(at(130));
        assert!(!images.contains(&a));
        assert_eq!((images.memory(), images.idle.load(Ordering::Relaxed)), (0, 0));
    }

    #[test]
    fn pixels_go_before_bytes_and_the_longest_unused_first() {
        const DATA: usize = 1 << 20;
        let mut images = store();
        // Los demas documentos llenan el margen: a este le queda el minimo, 16 MiB.
        images.idle.store(IMAGE_IDLE_BUDGET, Ordering::Relaxed);
        let start = Instant::now();
        let mut keys = Vec::new();
        for (i, name) in ["a", "b", "c", "d"].into_iter().enumerate() {
            images.begin_frame();
            let key = ready(&mut images, name, 1024, DATA);
            assert!(images.natural_bitmap(&key).is_some());
            keys.push(key);
            // Las anteriores ya estaban sueltas; esta queda suelta ahora.
            images.begin_frame();
            keep(&mut images, &[], start + Duration::from_secs(i as u64));
        }
        // Cuatro de 4 MiB de pixeles y 1 de bytes pasan de 16: sueltan pixeles las dos primeras, y ninguna se va.
        let pixels = |images: &Images, k: &Rc<str>| images.entries[k].bitmap.is_some();
        assert_eq!(keys.iter().map(|k| pixels(&images, k)).collect::<Vec<_>>(), [false, false, true, true]);
        assert!(keys.iter().all(|k| images.contains(k)));
        // Sin pixeles que soltar, se van enteras las de antes.
        let big = ready(&mut images, "e", 4, 14 * DATA);
        images.begin_frame();
        keep(&mut images, &[], start + Duration::from_secs(9));
        assert_eq!(keys.iter().map(|k| images.contains(k)).collect::<Vec<_>>(), [false, false, false, false]);
        // Al recortar se baja hasta tres cuartos del margen: la nueva, de 14 MiB, tampoco se queda.
        assert!(!images.contains(&big));
        assert_eq!(images.idle.load(Ordering::Relaxed), IMAGE_IDLE_BUDGET);
    }

    #[test]
    fn hidden_pages_and_single_use_responses_keep_nothing_loose() {
        let mut images = store();
        let now = Instant::now();
        let key: Rc<str> = "a".into();
        images.add(&key, false);
        images.set_single_use(&key);
        let data = sillar_image::encode_png(4, 4, &[0; 64], PixelFormat::Straight).unwrap();
        images.receive(&key, &data);
        images.finish(&key, true, false);
        keep(&mut images, &[], now);
        assert!(!images.contains(&key));
        let b = ready(&mut images, "b", 4, 0);
        keep(&mut images, &[], now);
        assert!(images.contains(&b));
        images.set_visible(false);
        assert!(!images.contains(&b));
        let c = ready(&mut images, "c", 4, 0);
        keep(&mut images, &[], now);
        assert!(!images.contains(&c));
        assert_eq!((images.memory(), images.idle.load(Ordering::Relaxed)), (0, 0));
    }
}
