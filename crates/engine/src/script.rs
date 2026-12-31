//! Puente con `sillar-webapi`: la ventana de scripts de un documento y el `Host` que le da el
//! motor.
//!
//! Mientras corre un script la vista esta prestada a [`Bridge`] (ver [`crate::dom::Lent`]):
//! con ella responde en el acto geometria, estilos, desplazamiento y `matchMedia`, y le aplica
//! las mutaciones del DOM, de modo que una lectura de layout tras un cambio ve el cambio. Lo
//! que necesita al anfitrion del motor (red, navegacion, consola, titulo) o al propio
//! documento del motor (hojas de estilo e imagenes de elementos nuevos) se anota en [`Queue`]
//! y se atiende al volver, en `Doc::drain`.
//!
//! Decisiones:
//! - `alert`, `confirm` y `prompt` bloquean el script hasta que se contestan
//!   (`ScriptServices::dialog`); la espera no gasta su presupuesto de tiempo, que es de CPU.
//! - `:hover` y `:active` salen de la vista; `:visited` nunca llega a los scripts.
//!
//! No soportado: la seleccion hecha por scripts no se pinta; `IntersectionObserver` no
//! descuenta los recortes de los ancestros con `overflow`; los valores usados de
//! `getComputedStyle` solo cubren `width` y `height`.

use crate::clipboard::ClipboardOp;
use crate::controls;
use crate::dom::Loan;
use crate::hooks::DomEvent;
use crate::host::{self, ConsoleLevel, Key, ScriptOptions, ScriptServices, StorageOp, StorageReply};
use crate::input::Align;
use crate::order::{Seat, Used};
use crate::view::View;
use sillar_css::values::{Content, Display, TransformBox};
use sillar_css::{DeclarationBlock, MediaList, ParseOptions, PropertyValue, PseudoElement, StateFlags, Value};
use sillar_dom::{Document, NodeId};
use sillar_html::Parser;
use sillar_url::Url;
use sillar_webapi as w;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Mensajes de consola que se guardan entre dos vaciados.
const MAX_CONSOLE: usize = 256;
/// Bytes que puede tener el texto de un dialogo (el navegador ensena menos).
const MAX_DIALOG: usize = 16 << 10;
/// Peticiones, navegaciones y demas avisos que se guardan entre dos vaciados.
const MAX_QUEUED: usize = 4096;

/// Mensaje que sale hacia otra ventana.
pub(crate) enum Outgoing {
    /// `postMessage`: destino, origen exigido, datos y puertos que lleva.
    Window(w::WindowRef, String, Vec<u8>, Vec<(u64, u64)>),
    /// Para un puerto que esta en otra ventana.
    Port(u64, Vec<u8>, Vec<(u64, u64)>),
    Close(u64),
    /// `new SharedWorker`: antes que los mensajes que se manden a su puerto.
    SharedWorker(Box<w::SharedWorkerRequest>),
    /// El hilo de esta pagina oculta termino (o su script no cargo).
    SharedWorkerClosed(bool),
    /// Para los service workers: (contexto, bytes). En orden con los mensajes de los puertos que
    /// pueda llevar dentro. Tampoco se descarta.
    ServiceWorker(u32, Vec<u8>),
    /// Abrir, cerrar o enfocar una ventana: en orden con sus mensajes.
    Op(w::WindowOp),
    /// `focus()` de un elemento, o de la ventana (`None`): en orden con sus mensajes.
    Focus(Option<NodeId>),
}

/// Llamadas a `window.stop()` de un mismo turno que separan lo pedido; las demas no.
const MAX_STOPS: usize = 4;

/// Lo que los scripts pidieron y aun no se ha atendido.
#[derive(Default)]
pub(crate) struct Queue {
    /// Lo que su agente lleva apartado en este turno (ver `order`).
    pub used: Used,
    /// Algun documento en blanco de un marco tiene recursos por pedir.
    pub blank: bool,
    pub console: Vec<(ConsoleLevel, String, String, u32)>,
    pub console_dropped: u32,
    /// Con el worker que la pidio (0: el documento).
    pub fetches: Vec<(u64, w::FetchRequest, u32)>,
    pub aborts: Vec<u64>,
    /// Bytes consumidos de cuerpos de `fetch()` ([`w::Host::net_read`]), por peticion.
    pub reads: Vec<(w::RequestId, usize)>,
    /// Ordenes de WebSocket, en orden.
    pub ws: Vec<WsOp>,
    pub navigations: Vec<w::NavigationRequest>,
    /// Las pedidas desde documentos en blanco de marcos.
    pub blank_navigations: Vec<w::BlankNavigation>,
    /// `scrollIntoView` en un documento en blanco: (por donde se llega, nodo, `block`).
    pub blank_reveals: Vec<(Vec<w::FrameStep>, NodeId, String)>,
    /// Cuantas navegaciones se pidieron antes del primer `window.open`.
    pub navigations_first: Option<usize>,
    pub reload: bool,
    /// Cambios de entrada del historial dentro del documento.
    pub history: Vec<w::HistoryUpdate>,
    /// Titulo puesto antes de una entrada nueva de `history` (su posicion): es de la que se deja.
    pub history_titles: Vec<(usize, String)>,
    /// Lo que la Navigation API pide al historial, en orden.
    pub history_commands: Vec<w::HistoryCommand>,
    /// Lo pedido antes de cada `window.stop()` de este turno: sale y se abandona, y lo de
    /// despues sigue.
    pub stops: Vec<Queue>,
    pub go: Vec<i32>,
    /// Mensajes a otras ventanas y sus puertos, en orden. No se descartan y no tienen tope: son
    /// memoria del renderer como los datos que envian, y el que se pasa se cierra a la vista.
    pub messages: Vec<Outgoing>,
    /// IndexedDB: (contexto, bytes). No se descartan: sin ellos las transacciones no acaban.
    pub idb: Vec<(u32, Vec<u8>)>,
    /// Cache Storage: (contexto, bytes). Tampoco se descartan: la pagina ya conto con ellos.
    pub cache: Vec<(u32, Vec<u8>)>,
    /// `BroadcastChannel` y Web Locks: (contexto, orden). Tampoco se descartan (un lock sin
    /// soltar bloquea a otras pestanas).
    pub coord: Vec<(u32, w::CoordOp)>,
    /// Peticiones de claves de acceso.
    pub credentials: Vec<w::credentials::CredentialsOp>,
    /// Lo que pide `navigator.mediaDevices`.
    pub capture: Vec<w::capture::CaptureOp>,
    /// Lo pedido a los dispositivos del equipo.
    pub devices: Vec<w::devices::DeviceOp>,
    /// Lo que hacen los `VideoDecoder`, con su numero.
    pub codecs: Vec<(u32, w::codecs::CodecOp)>,
    /// Navegaciones de otras ventanas: (destino, URL, reemplaza, con gesto).
    pub window_navs: Vec<(w::WindowRef, String, bool, bool)>,
    pub title: Option<String>,
    /// La politica de referente del documento, para lo que no espera a la cola (el
    /// `XMLHttpRequest` sincrono). No es de un turno: [`Queue::take`] la deja.
    pub referrer_policy: Option<crate::host::ReferrerPolicy>,
    pub frame: bool,
    /// Pantalla completa: (numero de peticion, entrar).
    pub fullscreen: Vec<(u32, bool)>,
    /// Marcos cuyo elemento salio de la pantalla completa.
    pub frame_exits: Vec<u32>,
    /// Marcos del agente cuyo elemento salio del documento.
    pub frames_removed: Vec<u32>,
    /// Bloqueo del puntero: (numero de peticion, pedirlo, sin aceleracion).
    pub pointer_lock: Vec<(u32, bool, bool)>,
    /// Elementos insertados, o cuyo recurso cambio.
    pub resources: Vec<NodeId>,
    /// Portapapeles: lo que piden los scripts, en orden.
    pub clipboard: Vec<ClipboardOp>,
    /// A quien puso un script `src` o `srcdoc` (`true`) y si ya estaba dentro (`frame_source_set`).
    pub sources_set: Vec<(NodeId, bool, bool)>,
    /// `<iframe>` a los que un script cambio o quito el `sandbox` (ver `Doc::frame_sandbox_set`).
    pub sandboxes_set: Vec<NodeId>,
    /// `<img>` cuya imagen puede ser otra, y si la cambiaron sus atributos.
    pub images: Vec<(NodeId, bool)>,
    /// Contenido nuevo de `<canvas>` (el ultimo de cada uno).
    pub canvases: Vec<(NodeId, Option<w::Bitmap>)>,
    /// `<canvas>` que pasan a mostrar una capa del anfitrion, o dejan de hacerlo.
    pub canvas_layers: Vec<(NodeId, Option<w::CanvasLayer>)>,
    /// Se quito algun nodo.
    pub removed: bool,
    /// Elementos cuyo texto cambio.
    pub texts: Vec<NodeId>,
    /// Elementos cuyo atributo `style` cambio un script (lo juzga la CSP; el que pone el CSSOM ya
    /// queda admitido).
    pub style_attrs: Vec<NodeId>,
    /// Politicas CSP de `<meta>` puestos por scripts: se atienden antes que todo lo demas.
    pub csp: Vec<String>,
    /// Cuantas de ellas habia antes del primer `window.open`.
    pub csp_first: Option<usize>,
    /// Controles cuyo valor o marca cambiaron los scripts.
    pub controls: Vec<NodeId>,
    pub focus: Option<Option<NodeId>>,
    /// Campos de fecha u hora de los que un script se llevo el foco.
    pub left_moments: Vec<NodeId>,
    /// El campo cuyo selector pidio `showPicker()`.
    pub picker: Option<NodeId>,
    pub scrolled: bool,
    /// Formularios que los scripts enviaron.
    pub submitted: Vec<NodeId>,
    pub(crate) next_fetch: u64,
    pub(crate) next_ws: u64,
}

/// Orden de un script sobre una conexion WebSocket.
pub(crate) enum WsOp {
    Open(u64, w::WsOpen),
    Send(u64, w::WsData),
    Close(u64, Option<u16>, String),
    Abort(u64),
}

impl Queue {
    /// Saca lo pendiente. El contador de peticiones sigue: sus identificadores no se repiten.
    pub fn take(&mut self) -> Queue {
        let (next_fetch, next_ws, referrer_policy) = (self.next_fetch, self.next_ws, self.referrer_policy);
        std::mem::replace(self, Queue { next_fetch, next_ws, referrer_policy, ..Queue::default() })
    }

    /// Guarda algo para el portapapeles; `false` si hay demasiado pendiente. De las copias que
    /// no esperan respuesta solo queda la ultima.
    fn clipboard(&mut self, op: ClipboardOp) -> bool {
        if matches!(op, ClipboardOp::Write(0, _)) {
            self.clipboard.retain(|o| !matches!(o, ClipboardOp::Write(0, _)));
        }
        let bytes: usize = self.used.clipboard_bytes + self.clipboard.iter().map(ClipboardOp::bytes).sum::<usize>();
        let room = self.used.clipboard + self.clipboard.len() < crate::limits::MAX_CLIPBOARD_OPS
            && bytes.saturating_add(op.bytes()) <= 2 * crate::limits::MAX_CLIPBOARD_PIXELS;
        if room {
            self.clipboard.push(op);
        }
        room
    }
}

/// Reloj del documento: el del sistema adelantado lo que marca `tick` (el anfitrion puede ir por
/// delante), o, con el reloj manual ([`crate::Page::set_manual_clock`], pruebas), solo el que marca
/// `tick`: entre dos `tick` no pasa el tiempo, aunque la maquina tarde.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DocTime {
    ahead: Duration,
    fixed: Option<Instant>,
    /// Con `fixed`, lo que avanza en cada lectura de los scripts (ver
    /// [`crate::Page::set_manual_clock_step`]).
    step: Duration,
    /// La rejilla de `performance.now()` del documento, si ejecuta scripts.
    grid: Option<Grid>,
}

/// Los instantes que da `performance.now()`: multiplos de su resolucion desde su origen. Lo que
/// llega a la vista y a las animaciones cae en ellos; con el instante exacto, leer una posicion
/// o una opacidad daria un reloj mucho mas fino.
#[derive(Clone, Copy, Debug)]
struct Grid {
    origin: Instant,
    res_ms: f64,
}

impl Grid {
    /// `at` como lo daria `performance.now()`: el mismo redondeo, con el mismo salto.
    fn snap(self, at: Instant) -> Instant {
        let ms = at.saturating_duration_since(self.origin).as_secs_f64() * 1000.0;
        let steps = (sillar_webapi::clamp_time(ms, self.res_ms) / self.res_ms).round();
        self.origin + Duration::from_nanos(steps as u64 * (self.res_ms * 1e6).round() as u64)
    }
}

impl DocTime {
    /// El del sistema, `ahead` por delante.
    pub(crate) fn ahead(ahead: Duration) -> DocTime {
        DocTime { ahead, fixed: None, step: Duration::ZERO, grid: None }
    }
    /// Parado en `at` hasta el siguiente `tick`.
    pub(crate) fn fixed(at: Instant) -> DocTime {
        DocTime { ahead: Duration::ZERO, fixed: Some(at), step: Duration::ZERO, grid: None }
    }
    /// El mismo, avanzando `step` en cada lectura de los scripts si esta parado.
    pub(crate) fn with_step(self, step: Duration) -> DocTime {
        DocTime { step, ..self }
    }
    /// El instante del reloj manual, si lo es.
    pub(crate) fn fixed_at(self) -> Option<Instant> {
        self.fixed
    }
    /// El mismo, con los instantes en la rejilla de un documento creado en `origin`.
    fn with_grid(self, origin: Instant, isolated: bool) -> DocTime {
        let res_ms = if isolated { sillar_webapi::limits::ISOLATED_TIMER_RESOLUTION_MS } else { sillar_webapi::limits::TIMER_RESOLUTION_MS };
        DocTime { grid: Some(Grid { origin, res_ms }), ..self }
    }
    /// El mismo, con la rejilla de `other`: la del documento no cambia con cada `tick`.
    pub(crate) fn on_grid_of(self, other: DocTime) -> DocTime {
        DocTime { grid: other.grid, ..self }
    }
    /// El instante exacto, para plazos y temporizadores.
    fn raw(self) -> Instant {
        self.fixed.unwrap_or_else(|| Instant::now() + self.ahead)
    }
    /// `at` en la rejilla del documento.
    pub(crate) fn snap(self, at: Instant) -> Instant {
        self.grid.map_or(at, |g| g.snap(at))
    }
    /// El instante de la vista.
    pub(crate) fn now(self) -> Instant {
        self.snap(self.raw())
    }
}

/// Milisegundos que han pasado en el reloj del sistema desde `origin_ms`. Mas de una hora no es una
/// carga, es un reloj que han cambiado (o un origen inventado): 0.
fn since_ms(origin_ms: f64) -> f64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0);
    let since = now - origin_ms;
    if (0.0..=3_600_000.0).contains(&since) { since } else { 0.0 }
}

struct Clock {
    start: Instant,
    time: Cell<DocTime>,
    /// Instante fijo mientras corre una tarea de los scripts, para lo que hacen con la vista:
    /// una animacion puesta en un instante y su estilo leido despues en la misma tarea se
    /// muestrean en el mismo momento, como en los navegadores (el estilo no avanza dentro de una
    /// tarea). `performance.now()` sigue avanzando.
    held: Cell<Option<Instant>>,
}

impl Clock {
    fn read(&self) -> DocTime {
        let t = self.time.get();
        if let Some(at) = t.fixed
            && !t.step.is_zero()
        {
            self.time.set(DocTime { fixed: Some(at + t.step), ..t });
        }
        t
    }
    fn now(&self) -> Instant {
        self.read().now()
    }
    fn view_now(&self) -> Instant {
        self.held.get().unwrap_or_else(|| self.now())
    }
    fn ms(&self) -> f64 {
        // Sin redondear: los temporizadores lo quieren exacto, y `performance.now()` lo redondea.
        self.read().raw().saturating_duration_since(self.start).as_secs_f64() * 1000.0
    }
}

/// Del `sandbox` del documento: si lo deja con origen opaco, lo que le deja navegar (ver
/// `WindowOptions::sandbox_navigation`) y si lo deja sin formularios.
pub(crate) type Sandbox = (bool, Option<(bool, bool)>, bool);

/// Ventana de scripts de un documento, con lo que comparte con su `Host`.
pub(crate) struct Script {
    pub window: w::Window,
    pub loan: Loan<View>,
    pub q: Rc<RefCell<Queue>>,
    /// Su sitio en el agente, si comparte runtime (ver `order`).
    pub seat: Seat,
    clock: Rc<Clock>,
    /// Lo de las emergentes en blanco que creo su documento y aun no tienen pagina.
    popups: Popups,
}

type Popups = Rc<RefCell<Vec<(u32, Parts)>>>;

/// Donde el puente de una emergente sin pagina recibe los servicios de la que le den.
type Slot = Rc<RefCell<Option<Services>>>;

pub(crate) type Services = Rc<RefCell<dyn ScriptServices>>;

/// Lo de un [`Script`] sin su ventana.
#[derive(Clone)]
struct Parts(Loan<View>, Rc<RefCell<Queue>>, Seat, Rc<Clock>, Popups, Slot);

impl Script {
    /// Crea la ventana, que se queda con el parser. `doc` es (URL, tipo, codificacion) del
    /// documento; `clock`, el origen de su reloj y el adelanto actual, y `env`, con que despertar
    /// al motor, sus fuentes y, si comparte runtime con otros documentos, su agente y su pagina.
    /// Falla si el motor JS no arranca.
    pub fn new(
        o: &ScriptOptions,
        parser: Parser,
        doc: (&Url, &str, &str),
        csp: Vec<String>,
        clock: (Instant, DocTime),
        frame: Option<&host::FrameOptions>,
        env: (host::Waker, std::sync::Arc<sillar_text::FontDb>, Option<(&mut w::Agent, u32)>, Sandbox),
    ) -> Result<Script, String> {
        let ((url, content_type, charset), (start, time), (waker, fonts, agent, (opaque, sandbox_navigation, sandboxed_forms))) = (doc, clock, env);
        let loan: Loan<View> = Rc::default();
        let q: Rc<RefCell<Queue>> = Rc::default();
        let seat: Seat = Rc::default();
        let popups: Popups = Rc::default();
        // El reloj de la pagina cuenta desde que se pidio el documento: lo que tardo la respuesta ya
        // ha pasado. `responseStart` es la ultima marca.
        let waited = o.navigation.response.marks.last().copied().unwrap_or(0.0).clamp(0.0, 3_600_000.0);
        // Y tambien lo que paso desde entonces (el viaje hasta aqui, un proceso que arranca): sin eso
        // `timeOrigin + performance.now()` se queda atras de `Date.now()` para siempre.
        // Se cuenta hasta `start`, no hasta ahora: lo que separa las dos lecturas adelantaria el reloj.
        let waited = if time.fixed.is_none() { waited.max(since_ms(o.time_origin_ms) - start.elapsed().as_secs_f64() * 1000.0) } else { waited };
        let start = start.checked_sub(std::time::Duration::from_secs_f64(waited / 1000.0)).unwrap_or(start);
        let time = time.with_grid(start, o.cross_origin_isolated);
        let clock = Rc::new(Clock { start, time: Cell::new(time), held: Cell::new(None) });
        let bridge = Bridge {
            view: loan.clone(),
            q: q.clone(),
            seat: seat.clone(),
            services: o.services.clone(),
            clock: clock.clone(),
            waker,
            threads: None,
            kit: None,
            fonts,
            audio_thread: o.audio_thread,
            popups: popups.clone(),
            slot: None,
        };
        let inherited = o.inherited.as_ref().filter(|_| url.scheme() == "about");
        let options = w::WindowOptions {
            url: url.as_str().to_string(),
            referrer: o.referrer.clone(),
            content_type: content_type.to_string(),
            charset: charset.to_string(),
            languages: o.languages.clone(),
            limits: sillar_js::Limits { heap_bytes: o.heap_bytes, ..sillar_js::Limits::default() },
            task_time_limit: o.task_time,
            budget_clock: o.budget_clock,
            csp,
            cookies_allowed: o.cookies_allowed,
            data_blocked: o.data_blocked,
            time_origin: o.time_origin_ms,
            navigation: o.navigation.clone(),
            cross_origin_isolated: o.cross_origin_isolated,
            frame_depth: frame.map_or(0, |f| f.depth.max(1)),
            ancestor_origins: frame.map(|f| f.ancestor_origins.clone()).unwrap_or_default(),
            frame_name: frame.map(|f| f.name.clone()).unwrap_or_default(),
            frame_link: frame.and_then(|f| f.link),
            origin: if opaque { Some("null".to_string()) } else { frame.map(|f| f.origin.clone()).or_else(|| inherited.map(|i| i.0.clone())) },
            sandboxed_origin: opaque,
            sandbox_navigation,
            sandboxed_forms,
            base_url: frame.map(|f| &f.base).or_else(|| inherited.map(|i| &i.1)).filter(|b| !b.is_empty() && url.scheme() == "about").cloned(),
            budget: o.budget.clone(),
            canvas_noise: o.canvas_noise,
            pdf_viewer: o.pdf_viewer,
        };
        let bridge: Box<dyn w::Host> = Box::new(bridge);
        // En el runtime de su agente, si lo tiene y cabe; si no, con uno suyo.
        let made = match agent {
            Some((agent, page)) => w::Window::new_in(agent, page, bridge, options.clone(), parser)?,
            None => Err((bridge, parser)),
        };
        let mut window = match made {
            Ok(window) => window,
            Err((bridge, parser)) => w::Window::with_parser(bridge, options, parser)?,
        };
        let zone: Vec<(i64, i32)> = o.time_zone.iter().map(|c| (c.from_ms, c.offset_s)).collect();
        window.set_timezone(&zone, &o.zone);
        Ok(Script { window, loan, q, seat, clock, popups })
    }

    /// El documento inicial de la emergente `key` que creo este, para la pagina `page`, con lo
    /// que pidio mientras tanto en su cola.
    pub(crate) fn adopt_popup(&mut self, agent: &mut w::Agent, key: u32, page: u32, services: Services) -> Option<Script> {
        let window = self.window.adopt_popup(agent, key, page)?;
        let mut all = self.popups.borrow_mut();
        let at = all.iter().position(|p| p.0 == key)?;
        let Parts(loan, q, seat, clock, popups, slot) = all.remove(at).1;
        *slot.borrow_mut() = Some(services);
        Some(Script { window, loan, q, seat, clock, popups })
    }

    /// Es el documento de una ventana flotante de documento.
    pub(crate) fn is_picture(&self) -> bool {
        self.window.is_picture()
    }

    /// Su agente tiene algo apartado que sale antes que lo de su cola.
    pub(crate) fn held_back(&self) -> bool {
        self.seat.borrow().as_ref().is_some_and(|(order, _)| order.waiting())
    }

    pub(crate) fn set_clock(&self, time: DocTime) {
        self.clock.time.set(time.on_grid_of(self.clock.time.get()));
    }

    /// El reloj tal como lo dejaron las lecturas de los scripts.
    pub(crate) fn clock_time(&self) -> DocTime {
        self.clock.time.get()
    }

    /// Fija el instante de la vista hasta [`Script::release_clock`] (ver [`Clock::held`]);
    /// dentro de otra tarea ya fijada se conserva el de fuera. Devuelve lo que habia.
    pub fn hold_clock(&self) -> Option<Instant> {
        let outer = self.clock.held.get();
        if outer.is_none() {
            self.clock.held.set(Some(self.clock.now()));
        }
        outer
    }

    pub fn release_clock(&self, outer: Option<Instant>) {
        self.clock.held.set(outer);
    }

    /// Milisegundos del reloj de los scripts.
    pub fn now_ms(&self) -> f64 {
        self.clock.ms()
    }

    /// Instante del reloj del motor que corresponde a `ms` del de los scripts.
    pub fn instant(&self, ms: f64) -> Instant {
        self.clock.start + Duration::from_secs_f64((ms.max(0.0) / 1000.0).min(1e9))
    }
}

fn level(l: w::ConsoleLevel) -> ConsoleLevel {
    match l {
        w::ConsoleLevel::Log => ConsoleLevel::Log,
        w::ConsoleLevel::Debug => ConsoleLevel::Debug,
        w::ConsoleLevel::Info => ConsoleLevel::Info,
        w::ConsoleLevel::Warn => ConsoleLevel::Warn,
        w::ConsoleLevel::Error => ConsoleLevel::Error,
    }
}

fn rect(r: sillar_layout::Rect) -> w::Rect {
    w::Rect { x: f64::from(r.x), y: f64::from(r.y), width: f64::from(r.w), height: f64::from(r.h) }
}

/// Longitud en px de un valor resuelto como `12px`.
pub(crate) fn px(st: &sillar_css::ComputedStyle, property: &str) -> f32 {
    st.resolved_value(property).strip_suffix("px").and_then(|v| v.parse().ok()).map_or(0.0, |v: f32| v * st.zoom_factor())
}

/// El nombre de un pseudoelemento sin sus dos puntos: uno o dos, no mas.
fn pseudo_name(p: &str) -> &str {
    p.strip_prefix("::").or_else(|| p.strip_prefix(':')).unwrap_or(p)
}

/// El de un pseudoelemento de transicion que no existe (sin transicion, o con un nombre que no
/// tiene): le alcanzan igual las reglas de la hoja del navegador. `None` si `name` no es de uno.
fn absent_transition_style(element: &sillar_css::ComputedStyle, name: &str) -> Option<Rc<sillar_css::ComputedStyle>> {
    let sheet = sillar_view_transition::absent(name)?;
    let mut st = sillar_css::ComputedStyle::inheriting(element, &sillar_css::ComputedStyle::initial());
    for d in DeclarationBlock::parse(sheet, &ParseOptions::default()).declarations() {
        if let Value::Parsed(v) = &d.value {
            st.adjust_both(|s| s.set(v.clone()));
        }
    }
    Some(Rc::new(st))
}

/// Estilo de un pseudoelemento al que no alcanza ninguna regla: hereda del elemento, y `::before`
/// y `::after` no generan contenido. `None` si el nombre no es de un pseudoelemento.
fn empty_pseudo_style(element: &sillar_css::ComputedStyle, pseudo: &str) -> Option<Rc<sillar_css::ComputedStyle>> {
    let (display, generated) = match pseudo_name(pseudo) {
        "before" | "after" => (Display::Inline, true),
        "first-line" | "first-letter" | "selection" => (Display::Inline, false),
        "marker" => (Display::InlineBlock, false),
        "backdrop" | "placeholder" => (Display::Block, false),
        _ => return None,
    };
    let mut st = sillar_css::ComputedStyle::inheriting(element, &sillar_css::ComputedStyle::initial());
    st.adjust_both(|s| s.set(PropertyValue::display(display)));
    if generated {
        st.adjust_both(|s| s.set(PropertyValue::content(Content::None)));
    }
    Some(Rc::new(st))
}

/// Posicion en bytes de un desplazamiento en unidades UTF-16.
fn utf16_to_byte(s: &str, units: u32) -> usize {
    let mut left = units as usize;
    for (i, c) in s.char_indices() {
        if left == 0 {
            return i;
        }
        left = left.saturating_sub(c.len_utf16());
    }
    s.len()
}

mod frameview;

struct Bridge {
    view: Loan<View>,
    q: Rc<RefCell<Queue>>,
    seat: Seat,
    services: Rc<RefCell<dyn ScriptServices>>,
    clock: Rc<Clock>,
    waker: host::Waker,
    /// Servicios de los workers, creados con el primero.
    threads: Option<std::sync::Arc<dyn w::ThreadServices>>,
    /// Rasterizador y texto de los lienzos, creados con el primero.
    kit: Option<std::sync::Arc<crate::canvas2d::CanvasKit>>,
    fonts: std::sync::Arc<sillar_text::FontDb>,
    /// Ver `ScriptOptions::audio_thread`.
    audio_thread: Option<fn()>,
    popups: Popups,
    /// Solo en el de una emergente sin pagina aun: mientras, `services` son los de quien la
    /// abrio.
    slot: Option<Slot>,
}

/// Lo que los workers piden desde su hilo: la criptografia del anfitrion y despertar al motor.
struct Threads {
    crypto: std::sync::Arc<dyn host::ThreadCrypto>,
    waker: host::Waker,
    /// Las fuentes del sistema, base de las que carga cada worker.
    fonts: std::sync::Arc<sillar_text::FontDb>,
    kit: std::sync::Arc<crate::canvas2d::CanvasKit>,
    gl: Option<std::sync::Arc<dyn host::ThreadWebGl>>,
    /// Lo que decodifica el sistema, como lo tenia la pagina al crear el primer worker.
    formats: sillar_media::mime::Formats,
    files: Option<std::sync::Arc<dyn host::ThreadFiles>>,
    cookies: Option<std::sync::Arc<dyn host::ThreadCookies>>,
}

impl w::ThreadServices for Threads {
    fn cookie_get(&self) -> String {
        self.cookies.as_ref().map_or_else(String::new, |c| c.cookies())
    }
    fn cookie_set(&self, line: &str) {
        if let Some(c) = &self.cookies {
            c.set_cookie(line);
        }
    }
    fn random_bytes(&self, out: &mut [u8]) {
        self.crypto.random_bytes(out);
    }
    fn digest(&self, algorithm: w::DigestAlgorithm, data: &[u8]) -> Option<Vec<u8>> {
        let alg = match algorithm {
            w::DigestAlgorithm::Sha1 => host::DigestAlg::Sha1,
            w::DigestAlgorithm::Sha256 => host::DigestAlg::Sha256,
            w::DigestAlgorithm::Sha384 => host::DigestAlg::Sha384,
            w::DigestAlgorithm::Sha512 => host::DigestAlg::Sha512,
        };
        self.crypto.digest(alg, data)
    }
    fn wake(&self) {
        (self.waker)();
    }
    // Los lienzos de cada worker miden con las fuentes que el carga.
    fn script_fonts(&self) -> Option<Box<dyn w::fonts::ScriptFonts>> {
        let kit = self.kit.fork();
        let used = kit.clone();
        let changed = Box::new(move |db| used.set_fonts(db));
        let canvas = Box::new(move || Some(Box::new(crate::canvas2d::GfxCanvas::new(kit.clone())) as Box<dyn w::CanvasBackend>));
        Some(Box::new(crate::fonts::ScriptFontSet::new(self.fonts.clone(), changed, canvas)))
    }
    fn decode_image(&self, bytes: &[u8]) -> Option<w::Bitmap> {
        crate::canvas2d::decode(bytes)
    }
    fn webgl_backend(&self) -> Option<Box<dyn w::WebGlBackend>> {
        self.gl.as_ref()?.backend()
    }
    fn webgl2_enabled(&self) -> bool {
        self.gl.as_ref().is_some_and(|g| g.webgl2_enabled())
    }
    fn video_decodes(&self) -> bool {
        self.formats.has(sillar_media::mime::codec::H264)
    }
    fn can_play_type(&self, mime: &str) -> &'static str {
        self.formats.can_play_type(mime)
    }
    fn mse_webm(&self, mime: &str) -> bool {
        self.formats.mse_webm(mime)
    }
    fn file_read_now(&self, file: u64, offset: u64, len: u32) -> Option<Vec<u8>> {
        self.files.as_ref()?.read(file, offset, len)
    }
    fn private_files(&self) -> bool {
        self.files.as_ref().is_some_and(|f| f.private_files())
    }
    fn fs_call_now(&self, call: w::fsaccess::FsCall, cancelled: &dyn Fn() -> bool) -> Option<w::fsaccess::FsAnswer> {
        self.files.as_ref()?.fs(call, cancelled)
    }
    fn fs_post(&self, call: w::fsaccess::FsCall, done: w::fsaccess::Posted) -> Result<(), w::fsaccess::FsCall> {
        match &self.files {
            Some(files) => files.post(call, done),
            None => Err(call),
        }
    }
}

impl Bridge {
    /// Rasterizador de lienzos de la pagina; sigue las fuentes del documento.
    fn kit(&mut self) -> Option<std::sync::Arc<crate::canvas2d::CanvasKit>> {
        if self.kit.is_none() {
            self.kit = Some(crate::canvas2d::CanvasKit::new(self.fonts.clone()));
        }
        self.kit.clone()
    }

    /// Usa la vista prestada. Fuera de un prestamo (no deberia ocurrir) responde `d`.
    /// Formatos para una respuesta que depende del proceso de GPU: si el navegador aun no sabe
    /// que decodifica, se espera a que lo diga ([`host::ScriptServices::decided_media_formats`]).
    fn gpu_formats(&mut self) -> sillar_media::mime::Formats {
        let Some(f) = self.view(None, |v, _| Some(v.shared.media.borrow().formats())) else { return sillar_media::mime::Formats::new(Vec::new()) };
        if f.gpu_decided() {
            return f;
        }
        let Some(decided) = self.services.borrow_mut().decided_media_formats() else { return f };
        self.view((), |v, _| v.shared.media.borrow_mut().set_formats(decided.clone()));
        decided
    }

    fn view<R>(&mut self, d: R, f: impl FnOnce(&mut View, Instant) -> R) -> R {
        let now = self.clock.view_now();
        match self.view.borrow_mut().as_deref_mut() {
            Some(v) => f(v, now),
            None => d,
        }
    }

    /// Como [`Bridge::view`], con estilos y layout al dia.
    fn fresh<R>(&mut self, doc: &Document, d: R, f: impl FnOnce(&mut View) -> R) -> R {
        self.view(d, |v, now| {
            v.flush_for_script(doc, now);
            f(v)
        })
    }

    /// Como [`Bridge::fresh`], para medir cajas de HTML.
    fn boxes<R>(&mut self, doc: &Document, d: R, f: impl FnOnce(&mut View) -> R) -> R {
        self.view(d, |v, now| {
            v.flush_for_boxes(doc, now);
            f(v)
        })
    }

    /// Es el de una emergente que aun no tiene pagina: lo que es de una pagina (historial,
    /// `sessionStorage`, permisos) no se toma de la de quien la abrio.
    fn asleep(&mut self) -> bool {
        if let Some(given) = self.slot.as_ref().and_then(|s| s.borrow_mut().take()) {
            (self.services, self.slot) = (given, None);
        }
        self.slot.is_some()
    }

    fn services<R>(&mut self, d: R, f: impl FnOnce(&mut dyn ScriptServices) -> R) -> R {
        self.asleep();
        match self.services.try_borrow_mut() {
            Ok(mut s) => f(&mut *s),
            Err(_) => d,
        }
    }

    fn storage(&mut self, kind: w::StorageKind, op: StorageOp<'_>) -> Result<StorageReply, w::StorageError> {
        let session = kind == w::StorageKind::Session;
        if session && self.asleep() {
            return Err(w::StorageError::Denied);
        }
        self.services(Err(host::StorageError::Denied), |s| s.storage(session, op)).map_err(|e| match e {
            host::StorageError::Quota => w::StorageError::Quota,
            host::StorageError::Denied => w::StorageError::Denied,
        })
    }

    /// Abre un dialogo y espera la respuesta (ver `ScriptServices::dialog`).
    fn dialog(&mut self, kind: host::ScriptDialog<'_>, message: &str) -> Option<String> {
        self.services(None, |s| s.dialog(kind, crate::util::truncate(message, MAX_DIALOG)))
    }

    /// Caja de contenido de un elemento: (ancho, alto), a partir de su caja de borde.
    /// La caja de borde y la de contenido, sin transformaciones.
    fn content_size(v: &View, node: NodeId) -> Option<((f32, f32), f32, f32)> {
        let b = v.layout.border_size(node)?;
        let st = v.styles.style(node)?;
        let w = b.0 - px(&st, "border-left-width") - px(&st, "border-right-width") - px(&st, "padding-left") - px(&st, "padding-right");
        let h = b.1 - px(&st, "border-top-width") - px(&st, "border-bottom-width") - px(&st, "padding-top") - px(&st, "padding-bottom");
        Some((b, w.max(0.0), h.max(0.0)))
    }
}

/// `transform` de un elemento con transformacion: la matriz de su caja, o `none` sin ella, como
/// en Chrome. `None` deja el valor computado.
fn resolved_transform(v: &View, doc: &Document, node: NodeId, st: &sillar_css::ComputedStyle) -> Option<String> {
    match v.layout.border_size(node) {
        // Los porcentajes se refieren a la caja que dice `transform-box`.
        Some((w, h)) => {
            let content = matches!(st.effects.transform_box, TransformBox::ContentBox | TransformBox::FillBox);
            let (w, h) = content.then(|| Bridge::content_size(v, node)).flatten().map_or((w, h), |(_, cw, ch)| (cw, ch));
            let z = v.layout.zoom_of(node);
            Some(st.unzoomed().effects.transform.resolved(w / z, h / z))
        }
        // Las formas de un `<svg>` no tienen caja CSS: queda lo computado.
        None if doc.element(node).is_some_and(|e| e.namespace == sillar_dom::Namespace::Svg) => None,
        None => Some("none".into()),
    }
}

/// Las imagenes por `url()` de un estilo, absolutas: cada una respecto a su hoja. `None` sin
/// ninguna.
fn absolute_urls(v: &View, st: &sillar_css::ComputedStyle, property: &str) -> Option<String> {
    if !st.resolved_value(property).contains("url(") {
        return None;
    }
    let base = v.shared.base();
    Some(st.resolved_value_with_urls(property, &|u| {
        // Lo que solo es un fragmento apunta dentro del documento y queda asi.
        if u.url.starts_with('#') {
            return u.clone();
        }
        let own = u.base.as_ref().and_then(|b| Url::parse(b).ok());
        match own.as_ref().unwrap_or(&base).join(u.url.trim()) {
            Ok(url) => sillar_css::values::UrlRef { url: url.as_str().into(), base: None },
            Err(_) => u.clone(),
        }
    }))
}

impl Bridge {
    /// `scrollTo` (a una posicion) y `scrollBy` (con direccion), con su `scroll-snap`.
    fn scroll(&mut self, doc: &Document, node: Option<NodeId>, to: (f64, f64), behavior: w::ScrollBehavior, relative: bool) {
        let Some(n) = node.or(doc.document_element()) else { return };
        self.q.borrow_mut().scrolled = true;
        self.view((), |v, now| {
            v.flush_for_script(doc, now);
            let finite = |v: f64| if v.is_finite() { v as f32 } else { 0.0 };
            if controls::scroll_field(v, doc, n, (finite(to.0), finite(to.1))) {
                return;
            }
            let from = relative.then(|| v.layout.scroll_metrics(n)).map(|m| (m.left, m.top));
            let z = if doc.document_element() == Some(n) { 1.0 } else { v.layout.zoom_of(n) };
            let (x, y) = v.layout.snap_scroll(n, from, (finite(to.0) * z, finite(to.1) * z));
            let moved = v.scroll_as(doc, n, (x, y), behavior, now);
            v.root_scripted |= moved && doc.document_element() == Some(n);
        });
    }
}

impl Bridge {
    /// La cola, para pedir algo que sale del motor: en un agente, lo de sus documentos sale en el
    /// orden en que lo pidieron.
    fn out(&self) -> std::cell::RefMut<'_, Queue> {
        let used = self.seat.borrow().as_ref().map(|(order, page)| order.turn(*page, &self.q));
        let mut q = self.q.borrow_mut();
        q.used = used.unwrap_or_default();
        q
    }
}

impl w::Host for Bridge {
    fn control_synced(&mut self, doc: &Document, node: NodeId, state: &w::ControlState) {
        self.view((), |v, _| {
            v.mirror_control(doc, node, state);
        });
    }
    fn now(&mut self) -> f64 {
        self.clock.ms()
    }

    fn audio_open(&mut self, sample_rate: f32, channels: u32) -> Option<u32> {
        self.view(None, |v, _| v.shared.media.borrow_mut().audio_open(sample_rate, channels))
    }
    fn audio_write(&mut self, id: u32, samples: &[f32]) -> usize {
        self.view(0, |v, _| v.shared.media.borrow_mut().audio.write(id, samples))
    }
    fn audio_position(&mut self, id: u32) -> Option<f64> {
        self.view(None, |v, _| v.shared.media.borrow().audio.position(id))
    }
    fn audio_pause(&mut self, id: u32, paused: bool) {
        self.view((), |v, _| v.shared.media.borrow_mut().audio.pause(id, paused));
    }
    fn audio_close(&mut self, id: u32) {
        self.view((), |v, _| v.shared.media.borrow_mut().audio.close(id));
    }
    fn audio_thread(&mut self) -> Option<fn()> {
        self.audio_thread
    }
    fn media_capture(&mut self, doc: &Document, element: NodeId) -> Option<std::sync::Arc<dyn w::capture::AudioFeed>> {
        self.view(None, |v, _| v.shared.media.borrow_mut().capture(doc, element))
    }
    fn audio_stream(&mut self, id: u32) -> Option<Box<dyn w::AudioStream>> {
        self.view(None, |v, _| v.shared.media.borrow().audio.stream(id).map(|s| Box::new(s) as Box<dyn w::AudioStream>))
    }

    fn console(&mut self, l: w::ConsoleLevel, message: &str, source: &str, line: u32) {
        let mut q = self.out();
        if q.used.console + q.console.len() >= MAX_CONSOLE {
            q.console_dropped += 1;
            return;
        }
        q.console.push((level(l), crate::util::truncate(message, 4096).to_string(), crate::util::truncate(source, 1024).to_string(), line));
    }
    fn alert(&mut self, message: &str) {
        self.dialog(host::ScriptDialog::Alert, message);
    }
    fn confirm(&mut self, message: &str) -> bool {
        self.dialog(host::ScriptDialog::Confirm, message).is_some()
    }
    fn print_ask(&mut self) -> Option<bool> {
        self.services(None, |s| s.print_ask())
    }
    fn print_pages(&mut self, doc: Option<&Document>, title: &str) {
        let Some(setup) = self.services(None, |s| s.print_setup()) else { return };
        // Lo que los lienzos entregaron en esta misma tarea (las capas, ver `layer_print`) aun
        // esta en la cola: el papel lo lleva.
        let frames = self.q.borrow().canvases.clone();
        let pages = doc.and_then(|doc| {
            self.view(None, |v, now| {
                v.put_canvases(frames);
                Some(v.print(doc, now, &setup, &mut || false))
            })
        });
        self.services((), |s| s.printed(pages, title));
    }
    fn prompt(&mut self, message: &str, default: &str) -> Option<String> {
        self.dialog(host::ScriptDialog::Prompt(crate::util::truncate(default, MAX_DIALOG)), message)
    }

    fn screen_info(&mut self) -> Option<w::ScreenInfo> {
        self.view(None, |v, _| v.env.screen.map(|s| w::ScreenInfo { zoom: f64::from(v.env.zoom), ..s }))
    }
    fn viewport(&mut self) -> w::Viewport {
        self.view(w::Viewport::default(), |v, _| {
            let (width, height) = v.env.css_size();
            let (x, y) = v.root.map(|r| v.layout.scroll_metrics(r)).map_or((0.0, 0.0), |m| (m.left, m.top));
            w::Viewport {
                width: f64::from(width),
                height: f64::from(height),
                scroll_x: f64::from(x),
                scroll_y: f64::from(y),
                device_pixel_ratio: f64::from(v.env.px()),
            }
        })
    }
    fn client_rects(&mut self, doc: &Document, node: NodeId) -> Vec<w::Rect> {
        if doc.element(node).is_some_and(|e| e.namespace == sillar_dom::Namespace::Svg)
            && let Some(r) = self.fresh(doc, None, |v| crate::svg::page(v, doc).client_rect(node))
        {
            return vec![rect(r)];
        }
        self.boxes(doc, Vec::new(), |v| v.layout.client_rects(node).into_iter().map(rect).collect())
    }
    fn range_rects(&mut self, doc: &Document, start: (NodeId, u32), end: (NodeId, u32)) -> Vec<w::Rect> {
        self.fresh(doc, Vec::new(), |v| {
            let text = |n: NodeId| doc.get(n).and_then(|x| x.as_text()).map(|t| t.to_string());
            if start.0 == end.0
                && let Some(t) = text(start.0)
            {
                // Un rango vacio dentro de un texto es el cursor: una caja sin ancho, como en
                // Chrome y Firefox. Los editores la miden para colocar sus menus.
                if start.1 == end.1 {
                    let at = sillar_layout::TextPosition { node: start.0, offset: utf16_to_byte(&t, start.1) };
                    return v.layout.caret_rect(at).map(rect).into_iter().collect();
                }
                return v.layout.range_rects(start.0, utf16_to_byte(&t, start.1)..utf16_to_byte(&t, end.1)).into_iter().map(rect).collect();
            }
            // Como en el estandar (CSSOM View): el trozo elegido de cada texto y las cajas de los
            // elementos elegidos enteros. Un `<h1>` de dos lineas da sus dos lineas de texto, no
            // su caja.
            let mut out = Vec::new();
            if let Some(t) = text(start.0) {
                out.extend(v.layout.range_rects(start.0, utf16_to_byte(&t, start.1)..t.len()).into_iter().map(rect));
            }
            let (first, stop) = range_walk(doc, start, end);
            let mut cur = first;
            let mut budget = crate::limits::MAX_RANGE_RECT_NODES;
            let mut whole = std::collections::HashSet::new();
            while let Some(n) = cur.filter(|n| Some(*n) != stop) {
                budget -= 1;
                if budget == 0 {
                    break;
                }
                let Some(node) = doc.get(n) else { break };
                if let Some(t) = node.as_text() {
                    out.extend(v.layout.range_rects(n, 0..t.len()).into_iter().map(rect));
                    cur = after(doc, n);
                } else if node.as_element().is_some() {
                    // Como Chrome: la caja de cada elemento elegido entero cuyo padre no lo esta, y
                    // ademas el texto de dentro.
                    if !stop.is_some_and(|s| doc.ancestors(s).any(|a| a == n)) {
                        if !node.parent().is_some_and(|p| whole.contains(&p)) {
                            out.extend(v.layout.client_rects(n).into_iter().map(rect));
                        }
                        whole.insert(n);
                    }
                    cur = node.first_child().or_else(|| after(doc, n));
                } else {
                    cur = after(doc, n);
                }
            }
            if let Some(t) = text(end.0) {
                out.extend(v.layout.range_rects(end.0, 0..utf16_to_byte(&t, end.1)).into_iter().map(rect));
            }
            out
        })
    }
    fn font_faces(&mut self, doc: &Document) -> Vec<w::FontFaceEntry> {
        self.fresh(doc, Vec::new(), |v| {
            let faces = v.font_faces();
            faces.iter().map(|r| crate::fonts::entry(r, v.face_key(r), v.fonts.status(r))).collect()
        })
    }
    fn font_check(&mut self, doc: &Document, font: &str, text: &str) -> Option<bool> {
        self.fresh(doc, Some(true), |v| v.font_check(doc, font, text))
    }
    fn font_face_create(&mut self, doc: &Document, css: &str) -> Option<usize> {
        self.view(None, |v, _| v.create_font_face(doc, css))
    }
    fn font_face_status(&mut self, key: usize) -> &'static str {
        self.view("error", |v, _| v.font_face_status(key))
    }
    fn font_face_add(&mut self, key: usize, added: bool) -> bool {
        self.view(false, |v, _| v.add_font_face(key, added))
    }
    fn font_face_set(&mut self, doc: &Document, key: usize, name: &str, value: &str) {
        self.view((), |v, _| v.set_font_descriptor(doc, key, name, value))
    }
    fn font_face_load(&mut self, doc: &Document, key: usize) {
        self.view((), |v, now| v.load_font_face(doc, key, now))
    }
    fn font_face_binary(&mut self, doc: &Document, css: &str, bytes: &[u8]) -> Option<usize> {
        self.view(None, |v, _| v.create_binary_font_face(doc, css, bytes))
    }
    fn fonts_load(&mut self, doc: &Document, font: &str, text: &str) -> Option<Vec<usize>> {
        self.view(Some(Vec::new()), |v, now| {
            v.flush_for_script(doc, now);
            v.load_fonts(doc, font, text, now)
        })
    }
    fn fonts_loading(&mut self) -> bool {
        self.view(false, |v, _| v.fonts.set_loading())
    }
    fn fonts_pending(&mut self, doc: &Document) -> bool {
        self.view(false, |v, now| {
            v.flush(doc, now);
            v.fonts.set_loading()
        })
    }
    fn font_progress(&mut self, doc: &Document) -> w::FontProgress {
        self.view(w::FontProgress::default(), |v, now| v.font_progress(doc, now))
    }
    fn scroll_metrics(&mut self, doc: &Document, node: Option<NodeId>) -> w::ScrollMetrics {
        self.boxes(doc, w::ScrollMetrics::default(), |v| {
            let root = doc.document_element();
            let Some(n) = node.or(root) else { return w::ScrollMetrics::default() };
            let m = v.layout.scroll_metrics(n);
            let c = v.layout.client_rect(n);
            let (cw, ch) = if Some(n) == root {
                // El viewport sin sus barras de desplazamiento (el marco de la raiz ya las resta).
                let (vw, vh) = v.env.css_size();
                let inner = |c: f32, full: f32| if c > 0.0 { c.min(full) } else { full };
                (inner(c.w, vw), inner(c.h, vh))
            } else {
                (c.w, c.h)
            };
            // Un campo de texto desplaza lo suyo, que no tiene cajas.
            let (cw, width, height, (left, top)) =
                controls::scroll_extent(v, doc, n, (cw, ch)).unwrap_or((cw, m.width.max(cw), m.height.max(ch), (m.left, m.top)));
            // Con `zoom` se descuenta el del elemento (el viewport no lo lleva); lo que no desborda
            // mide lo mismo que su hueco tambien despues.
            let z = if Some(n) == root { 1.0 } else { v.layout.zoom_of(n) };
            let width = if z != 1.0 && width < cw + 1.0 { cw } else { width };
            let height = if z != 1.0 && height < ch + 1.0 { ch } else { height };
            // `client*` y `scroll*` dan pixeles enteros (CSSOM View).
            let (cw, ch, width, height) = ((cw / z).round(), (ch / z).round(), (width / z).round(), (height / z).round());
            let (left, top, x, y) = (left / z, top / z, c.x / z, c.y / z);
            w::ScrollMetrics {
                scroll_left: f64::from(left),
                scroll_top: f64::from(top),
                scroll_width: f64::from(width),
                scroll_height: f64::from(height),
                client_left: if Some(n) == root { 0.0 } else { f64::from(x) },
                client_top: if Some(n) == root { 0.0 } else { f64::from(y) },
                client_width: f64::from(cw),
                client_height: f64::from(ch),
            }
        })
    }
    fn offset_box(&mut self, doc: &Document, node: NodeId) -> w::OffsetBox {
        self.boxes(doc, w::OffsetBox::default(), |v| {
            let Some(r) = v.layout.offset_rect(doc, node) else { return w::OffsetBox::default() };
            let k = v.layout.zoom_of(node).recip();
            let r = sillar_layout::Rect::new(r.x * k, r.y * k, r.w * k, r.h * k);
            w::OffsetBox {
                parent: v.layout.offset_parent(doc, node),
                left: f64::from(r.x.round()),
                top: f64::from(r.y.round()),
                width: f64::from(r.w.round()),
                height: f64::from(r.h.round()),
            }
        })
    }
    fn scroll_to(&mut self, doc: &Document, node: Option<NodeId>, x: f64, y: f64, behavior: w::ScrollBehavior) {
        self.scroll(doc, node, (x, y), behavior, false);
    }
    fn scroll_relative(&mut self, doc: &Document, node: Option<NodeId>, x: f64, y: f64, behavior: w::ScrollBehavior) {
        self.scroll(doc, node, (x, y), behavior, true);
    }
    fn scroll_into_view(&mut self, doc: &Document, node: NodeId, block: &str, inline: &str, behavior: w::ScrollBehavior) {
        // Al momento, como en Chrome: lo que el script lea o desplace despues ya cuenta con ello.
        self.q.borrow_mut().scrolled = true;
        self.view((), |v, now| {
            v.flush_for_script(doc, now);
            v.reveal_as(doc, node, (Align::parse(block), Align::parse(inline)), Some((behavior, now)));
        });
    }
    fn fragment_jump(&mut self, doc: &Document, fragment: &str) {
        self.q.borrow_mut().scrolled = true;
        self.view((), |v, now| {
            v.flush_for_script(doc, now);
            v.go_to_fragment(doc, fragment, now);
        });
    }
    fn current_zoom(&mut self, doc: &Document, node: NodeId) -> f64 {
        self.boxes(doc, 1.0, |v| f64::from(v.layout.zoom_of(node)))
    }
    fn element_from_point(&mut self, doc: &Document, x: f64, y: f64) -> Option<NodeId> {
        self.fresh(doc, None, |v| v.hit_test(doc, x as f32, y as f32).map(|h| h.element))
    }
    fn elements_from_point(&mut self, doc: &Document, x: f64, y: f64) -> Vec<NodeId> {
        self.fresh(doc, Vec::new(), |v| v.elements_at(doc, x as f32, y as f32))
    }
    fn modify_selection(&mut self, doc: &Document, selection: [(NodeId, u32); 2], extend: bool, forward: bool, unit: w::Granularity) -> Option<(NodeId, u32)> {
        self.fresh(doc, None, |v| v.modify_selection(doc, selection[0], selection[1], extend, forward, unit))
    }
    fn find_text(&mut self, doc: &Document, query: &str, case: bool) -> Vec<[(NodeId, u32); 2]> {
        self.fresh(doc, Vec::new(), |v| crate::selection::find_points(doc, &v.styles, query, case))
    }
    fn caret_from_point(&mut self, doc: &Document, x: f64, y: f64) -> Option<(NodeId, u32, Option<w::Rect>)> {
        self.fresh(doc, None, |v| {
            let (node, offset, rect) = v.caret_from_point(doc, x as f32, y as f32)?;
            let rect = rect.map(|r| w::Rect { x: f64::from(r.x), y: f64::from(r.y), width: 0.0, height: f64::from(r.h) });
            Some((node, offset, rect))
        })
    }
    fn svg_geometry(&mut self, doc: &Document, node: NodeId, at: Option<f64>) -> Option<w::SvgGeometry> {
        self.fresh(doc, None, |v| crate::svg::page(v, doc).geometry(node, at))
    }
    fn svg_point_in(&mut self, doc: &Document, node: NodeId, at: (f64, f64), stroke: bool) -> bool {
        self.fresh(doc, false, |v| crate::svg::page(v, doc).point_in(node, at, stroke))
    }
    fn svg_text(&mut self, doc: &Document, node: NodeId) -> Vec<w::SvgChar> {
        self.fresh(doc, Vec::new(), |v| crate::svg::page(v, doc).text(node))
    }
    fn svg_text_span(&mut self, doc: &Document, node: NodeId, from: usize, count: usize) -> Option<((NodeId, u32), (NodeId, u32))> {
        self.fresh(doc, None, |v| crate::svg::page(v, doc).text_span(node, from, count))
    }
    fn svg_ctm(&mut self, doc: &Document, node: NodeId) -> Option<(w::Matrix2d, w::Matrix2d)> {
        self.fresh(doc, None, |v| crate::svg::page(v, doc).ctm(node))
    }
    fn svg_viewport(&mut self, doc: &Document, node: NodeId) -> (f64, f64, f64) {
        self.fresh(doc, (0.0, 0.0, 16.0), |v| crate::svg::page(v, doc).viewport(node))
    }
    fn box_sizes(&mut self, doc: &Document, node: NodeId) -> Option<w::BoxSizes> {
        self.boxes(doc, None, |v| {
            let (mut b, mut cw, mut ch) = Bridge::content_size(v, node)?;
            let st = v.styles.style(node)?;
            // Una caja en linea no tiene tamano que observar; una reemplazada, si.
            if st.resolved_value("display") == "inline" && !v.layout.is_replaced(node) {
                (b, cw, ch) = ((0.0, 0.0), 0.0, 0.0);
            }
            // `contentRect` empieza donde acaba el relleno de arriba y de la izquierda.
            let (x, y) = if cw > 0.0 || ch > 0.0 { (px(&st, "padding-left"), px(&st, "padding-top")) } else { (0.0, 0.0) };
            let s = f64::from(v.env.px());
            let (cw, ch, z) = (f64::from(cw), f64::from(ch), f64::from(v.layout.zoom_of(node)));
            let dev = ((cw * s).round(), (ch * s).round());
            let (cw, ch, x, y, b) = (cw / z, ch / z, f64::from(x) / z, f64::from(y) / z, (f64::from(b.0) / z, f64::from(b.1) / z));
            Some(w::BoxSizes { content: w::Rect { x, y, width: cw, height: ch }, border_box: b, content_box: (cw, ch), device_pixel_content_box: dev })
        })
    }
    fn intersection(&mut self, doc: &Document, target: NodeId, root: Option<NodeId>, margin: w::RootMargin, scroll: w::RootMargin) -> Option<w::Intersection> {
        // `root: document` es el viewport de este documento, sin mirar donde esta la pestana.
        let own = root == Some(doc.root());
        let root = root.filter(|_| !own);
        // La raiz implicita es el viewport sin sus barras: lo que mide `clientWidth` en la raiz.
        let page = root.is_none().then(|| self.scroll_metrics(doc, None));
        self.fresh(doc, None, |v| {
            // En un marco la raiz implicita es el viewport de la pestana, y sin saber donde queda
            // no se puede decir nada todavia.
            let inside = root.is_none() && !own && v.env.subframe;
            let place = match v.sight.place {
                Some(p) if inside => Some(p),
                None if inside => return Some(w::Intersection { pending: true, ..w::Intersection::default() }),
                _ => None,
            };
            let foreign = inside && v.env.foreign_to_top;
            // A un marco de otro origen ni `rootMargin` ni `scrollMargin`.
            let none = w::RootMargin::default();
            let (margin, scroll) = if foreign { (none, none) } else { (margin, scroll) };
            // Una forma de un `<svg>` no tiene caja: la recortan la de su `<svg>` y las de mas arriba.
            let boxed = v.layout.has_box(target);
            let host = if boxed { target } else { doc.ancestors(target).find(|&n| v.layout.has_box(n))? };
            let b = v.layout.bounding_client_rect(target).or_else(|| crate::svg::page(v, doc).client_rect(target))?;
            let base = match root {
                Some(r) => v.layout.intersection_root_rect(r)?,
                None => sillar_layout::Rect::new(0.0, 0.0, page?.client_width as f32, page?.client_height as f32),
            };
            // Sin la raiz entre sus bloques contenedores no hay nada que comparar: todo a cero,
            // como Chrome.
            let grow = |w: f32, h: f32| scroll.resolve(f64::from(w), f64::from(h)).map(|x| if x.is_finite() { x as f32 } else { 0.0 });
            let Some(seen) = v.layout.clip_to_root(host, !boxed, root, b, &grow) else { return Some(w::Intersection::default()) };
            let touching = crate::sight::touching;
            let grown = |r: sillar_layout::Rect| {
                let m = margin.resolve(f64::from(r.w), f64::from(r.h)).map(|x| if x.is_finite() { x as f32 } else { 0.0 });
                sillar_layout::Rect::new(r.x - m[3], r.y - m[0], (r.w + m[1] + m[3]).max(0.0), (r.h + m[0] + m[2]).max(0.0))
            };
            let (bounds, i) = match place {
                None => {
                    let r = grown(base);
                    (Some(r), seen.and_then(|b| touching(b, r)))
                }
                Some(p) => {
                    let px = v.env.px().max(f32::EPSILON);
                    let css = |r: sillar_gfx::IRect| sillar_layout::Rect::new(r.x as f32 / px, r.y as f32 / px, r.w as f32 / px, r.h as f32 / px);
                    let top = p.root.filter(|_| !foreign).map(css);
                    // Lo recortado por el viewport de este documento, y despues por lo de fuera.
                    let own = seen.and_then(|b| touching(b, base));
                    let i = match (p.clip, top) {
                        (Some(clip), Some(top)) => own.and_then(|b| touching(b, css(clip))).and_then(|b| touching(b, grown(top))),
                        // Con margen hace falta saber donde esta la pestana.
                        (None, Some(_)) if margin != none => return Some(w::Intersection { pending: true, ..w::Intersection::default() }),
                        _ => own.and_then(|b| p.shown.and_then(|s| touching(b, css(s)))),
                    };
                    (top.map(|t| grown(sillar_layout::Rect::new(0.0, 0.0, t.w, t.h))), i)
                }
            };
            let shown = rect(i.unwrap_or_default());
            let root_bounds = rect(bounds.unwrap_or_default());
            Some(w::Intersection {
                bounding: rect(b),
                root_bounds,
                intersection: shown,
                is_intersecting: i.is_some(),
                hidden_root: bounds.is_none(),
                pending: false,
            })
        })
    }
    fn unoccluded(&mut self, doc: &Document, targets: &[NodeId]) -> Vec<bool> {
        // Lo que se ve de cada uno en el viewport, sin margenes ni raiz propia.
        let areas: Vec<(NodeId, sillar_layout::Rect)> = targets
            .iter()
            .map(|&n| {
                let i = self.intersection(doc, n, None, w::RootMargin::default(), w::RootMargin::default());
                let r = i.filter(|i| i.is_intersecting).map_or_else(Default::default, |i| i.intersection);
                (n, sillar_layout::Rect::new(r.x as f32, r.y as f32, r.width as f32, r.height as f32))
            })
            .collect();
        self.fresh(doc, vec![false; targets.len()], |v| v.unoccluded(doc, &areas))
    }
    fn image_state(&mut self, doc: &Document, node: NodeId) -> w::ImageState {
        self.view(w::ImageState::default(), |v, _| v.picture_state(doc, node))
    }
    fn image_changed(&mut self, doc: &Document, node: NodeId, forced: bool) {
        self.view((), |v, _| {
            if forced {
                v.shared.dirty_images.borrow_mut().insert(node);
                v.forget_decode(doc, node);
            } else if !v.shared.nodes.borrow().contains_key(&node) {
                // Recien creado por marcado o clonado: hasta que se atienda no esta `complete`, y
                // su `decode()` espera.
                v.shared.dirty_images.borrow_mut().insert(node);
            }
        });
        let mut q = self.q.borrow_mut();
        // Sin tope: la imagen que se quedara fuera no cargaria nunca.
        if q.images.last() != Some(&(node, forced)) {
            q.images.push((node, forced));
        }
    }

    fn register_property(&mut self, registration: sillar_css::Registration) -> bool {
        self.view(false, |v, _| {
            let new = v.styles.register_property(registration);
            if new {
                v.sheets_changed();
            }
            new
        })
    }

    fn computed_style(&mut self, doc: &Document, node: NodeId, pseudo: Option<&str>) -> Option<Rc<sillar_css::ComputedStyle>> {
        // Los valores computados no dependen del layout: no hace falta esperarlo.
        self.view(None, |v, now| {
            v.flush_style(doc, now, node);
            match pseudo {
                None => v.styles.style(node),
                Some(p) => {
                    let p = match pseudo_name(p) {
                        "before" => PseudoElement::Before,
                        "after" => PseudoElement::After,
                        "marker" => PseudoElement::Marker,
                        "backdrop" => PseudoElement::Backdrop,
                        "placeholder" => PseudoElement::Placeholder,
                        _ => v.styles.transition_pseudo(p)?,
                    };
                    v.styles.pseudo_style(node, p)
                }
            }
        })
    }
    fn resolved_style(&mut self, doc: &Document, node: NodeId, pseudo: Option<&str>) -> Option<Rc<sillar_css::ComputedStyle>> {
        if let Some(st) = self.computed_style(doc, node, pseudo) {
            return Some(st);
        }
        // `computed_style` ya puso los estilos al dia.
        self.view(None, |v, _| {
            let element = v.styles.style(node);
            let Some(p) = pseudo else { return element.or_else(|| v.unrendered_style(doc, node)) };
            let pseudo = match pseudo_name(p) {
                "before" => Some(PseudoElement::Before),
                "after" => Some(PseudoElement::After),
                "marker" => Some(PseudoElement::Marker),
                "backdrop" => Some(PseudoElement::Backdrop),
                "placeholder" => Some(PseudoElement::Placeholder),
                "first-line" => Some(PseudoElement::FirstLine),
                "first-letter" => Some(PseudoElement::FirstLetter),
                _ => v.styles.transition_pseudo(p),
            };
            let rendered = element.is_some();
            let element = match element {
                Some(e) => e,
                None => v.unrendered_style(doc, node)?,
            };
            let own = pseudo.and_then(|pe| match rendered {
                // Con caja solo llega aqui lo que `computed_style` no dio.
                // Un `::before` o `::after` sin `content` no genera caja, pero su estilo es el de
                // sus reglas (cssom-1): se calcula al pedirlo.
                true => v.styles.matched_pseudo_style(node, pe).or_else(|| {
                    let boxed = matches!(pe, PseudoElement::Before | PseudoElement::After);
                    boxed.then(|| v.unrendered_pseudo_style(doc, node, pe)).flatten()
                }),
                false => v.unrendered_pseudo_style(doc, node, pe),
            });
            own.or_else(|| absent_transition_style(&element, pseudo_name(p))).or_else(|| empty_pseudo_style(&element, p))
        })
    }
    fn used_value(&mut self, doc: &Document, node: NodeId, pseudo: Option<&str>, property: &str) -> Option<String> {
        if let Some(pseudo) = pseudo {
            // De los pseudoelementos, solo las imagenes de una transicion de vista.
            let size = matches!(property, "width" | "height");
            return size.then(|| self.view(None, |v, _| v.transition_used_size(doc, pseudo, property))).flatten();
        }
        // Las logicas pasan a la fisica que toca con el modo de escritura del elemento.
        let property = match property {
            p if p.contains("block") || p.contains("inline") => {
                let st = self.computed_style(doc, node, None)?;
                let (mode, dir) = (st.text.writing_mode, st.text.direction);
                match sillar_css::LonghandId::from_name(p) {
                    Some(id) => id.physical(mode, dir).name(),
                    None => p,
                }
            }
            p => p,
        };
        if matches!(property, "margin-top" | "margin-right" | "margin-bottom" | "margin-left" | "min-width" | "min-height" | "max-width" | "max-height") {
            // Lo anclado da lo que se uso al colocarlo.
            let st = self.computed_style(doc, node, None)?;
            if sillar_layout::depends_on_placement(&st) {
                // Un porcentaje o `auto` aun piden el usado, como sin ancla.
                let placed = self.fresh(doc, None, |v| v.layout.placed_style(node).map(|s| s.resolved_value(property)));
                if let Some(v) = placed.filter(|v| v != "auto" && !(property.starts_with("margin") && v.contains('%'))) {
                    return Some(v);
                }
            }
        }
        if matches!(property, "transform" | "min-width" | "min-height") {
            // Lo que no tiene estilo guardado (dentro de `display: none`) queda con lo computado.
            let st = self.computed_style(doc, node, None)?;
            if property != "transform" {
                let auto = st.resolved_value(property) == "auto";
                // `auto` solo lo sigue siendo en algunas cajas; en las demas es `0px`, como en Chrome.
                return auto.then(|| self.view(None, |v, _| (!v.layout.keeps_auto_min(doc, &v.styles, node, &st)).then(|| "0px".to_string()))).flatten();
            }
            // Sin transformacion es `none` con caja o sin ella: no hace falta colocar.
            if st.effects.transform.is_none() {
                return None;
            }
            return self.fresh(doc, None, |v| resolved_transform(v, doc, node, &st));
        }
        if matches!(property, "transform-origin" | "perspective-origin") {
            let st = self.computed_style(doc, node, None)?;
            let transform = property == "transform-origin";
            return self.fresh(doc, None, |v| v.layout.resolved_origin(node, &st, transform));
        }
        if matches!(
            property,
            "background-image"
                | "background"
                | "mask-image"
                | "mask"
                | "list-style-image"
                | "list-style"
                | "border-image-source"
                | "border-image"
                | "cursor"
                | "shape-outside"
        ) {
            let st = self.computed_style(doc, node, None)?;
            return self.view(None, |v, _| absolute_urls(v, &st, property));
        }
        if let Some((group, side)) = property.split_once('-').filter(|g| matches!(g.0, "margin" | "padding")) {
            let side = ["top", "right", "bottom", "left"].iter().position(|p| *p == side)?;
            let value = self.computed_style(doc, node, None)?.resolved_value(property);
            if value != "auto" && !value.contains('%') {
                return None;
            }
            return self.fresh(doc, None, |v| {
                let used = if group == "margin" { v.layout.used_margin(node, side)? } else { v.layout.used_padding(node, side)? };
                let m = used / v.layout.zoom_of(node);
                Some(format!("{}px", (f64::from(m) * 1000.0).round() / 1000.0))
            });
        }
        if let Some(side) = ["top", "right", "bottom", "left"].iter().position(|p| *p == property) {
            let st = self.computed_style(doc, node, None)?;
            // Sin posicionar queda el computado, y no hace falta colocar nada.
            if st.resolved_value("position") == "static" {
                return None;
            }
            return self.fresh(doc, None, |v| {
                // Lo computado no viene multiplicado: el hueco se mide como lo usado.
                let used = v.layout.used_inset(node, v.styles.style(node).as_deref().unwrap_or(&st), side)? / v.layout.zoom_of(node);
                Some(format!("{}px", (f64::from(used) * 1000.0).round() / 1000.0))
            });
        }
        if property == "line-height" {
            let st = self.computed_style(doc, node, None)?;
            return self.view(None, |v, _| {
                let used = controls::raised_line_height(doc, node, &st, &v.shared.shaper(), &v.shared.forms.borrow())?;
                Some(format!("{}px", (f64::from(used / st.zoom_factor()) * 1000.0).round() / 1000.0))
            });
        }
        if matches!(property, "grid-template-columns" | "grid-template-rows") {
            // Las pistas reales, incluidas las implicitas; los nombres de linea no se escriben.
            return self.fresh(doc, None, |v| {
                let (cols, rows) = v.layout.grid_tracks(node)?;
                let t = if property.ends_with("rows") { rows } else { cols };
                let z = f64::from(v.layout.zoom_of(node));
                let px = |x: &f32| format!("{}px", (f64::from(*x) / z * 1000.0).round() / 1000.0);
                (!t.is_empty()).then(|| t.iter().map(px).collect::<Vec<_>>().join(" "))
            });
        }
        if !matches!(property, "width" | "height") {
            return None;
        }
        self.fresh(doc, None, |v| {
            let (b, cw, ch) = Bridge::content_size(v, node)?;
            let st = v.styles.style(node)?;
            // Las cajas en linea no tienen ancho ni alto propios; las reemplazadas, si.
            if st.resolved_value("display") == "inline" && !v.layout.is_replaced(node) && !doc.element(node).is_some_and(|e| e.is_html("fieldset")) {
                return None;
            }
            let border = st.resolved_value("box-sizing") == "border-box";
            let x = match (property, border) {
                ("width", true) => b.0,
                ("width", false) => cw,
                (_, true) => b.1,
                (_, false) => ch,
            };
            Some(format!("{}px", (f64::from(x / v.layout.zoom_of(node)) * 1000.0).round() / 1000.0))
        })
    }
    fn media_matches(&mut self, query: &str) -> bool {
        self.view(false, |v, _| MediaList::parse_str(query).matches(v.styles.device()))
    }
    fn style_sheets(&mut self, doc: &Document) -> Vec<w::SheetInfo> {
        self.view(Vec::new(), |v, _| {
            v.install_pending_styles(doc);
            let list = v.slots.iter().enumerate().filter(|(_, s)| s.id.is_some() || s.scoped.is_some());
            list.map(|(i, s)| w::SheetInfo {
                id: i as u64,
                owner: s.owner,
                href: s.href.clone(),
                title: None,
                media: s.media.clone().unwrap_or_default(),
                disabled: s.scoped.as_ref().or_else(|| v.styles.sheet(s.id?)).is_some_and(|x| x.disabled),
            })
            .collect()
        })
    }
    fn style_sheet(&mut self, id: u64) -> Option<Rc<sillar_css::StyleSheet>> {
        self.view(None, |v, _| {
            let s = v.slots.get(usize::try_from(id).ok()?)?;
            s.scoped.as_ref().or_else(|| v.styles.sheet(s.id?)).cloned()
        })
    }
    fn modify_style_sheet(&mut self, id: u64, f: &mut dyn FnMut(&mut sillar_css::StyleSheet)) -> bool {
        self.view(false, |v, _| {
            let Some(slot) = usize::try_from(id).ok().and_then(|i| v.slots.get_mut(i)) else { return false };
            if let Some(s) = &mut slot.scoped {
                f(Rc::make_mut(s));
                v.shadow_changed();
                return true;
            }
            let Some(sid) = slot.id else { return false };
            let Some(s) = v.styles.sheet_mut(sid) else { return false };
            f(s);
            v.sheets_changed();
            true
        })
    }

    fn fetch(&mut self, request: w::FetchRequest) -> Option<w::RequestId> {
        self.fetch_from_worker(request, 0)
    }
    fn fetch_blocking(&mut self, request: w::FetchRequest, limit: std::time::Duration, max_bytes: usize) -> Option<w::BlockingResponse> {
        let (mut host_request, csp_src) = (fetch_request(&request), request.csp_src);
        host_request.referrer_policy = host_request.referrer_policy.or(self.q.borrow().referrer_policy);
        self.services(None, |s| s.fetch_blocking(host_request, csp_src, limit, max_bytes))
    }
    fn navigable_gone(&mut self) -> bool {
        self.services(false, |s| s.navigable_gone())
    }
    fn sync_xhr_allowed(&mut self) -> bool {
        self.services(false, |s| s.sync_xhr_allowed())
    }
    fn fetch_from_worker(&mut self, request: w::FetchRequest, worker: u32) -> Option<w::RequestId> {
        let mut q = self.out();
        if q.used.fetches + q.fetches.len() >= MAX_QUEUED {
            return None;
        }
        q.next_fetch += 1;
        let id = q.next_fetch;
        q.fetches.push((id, request, worker));
        Some(id)
    }
    fn net_read(&mut self, id: w::RequestId, bytes: usize) {
        let mut q = self.out();
        match q.reads.iter_mut().find(|r| r.0 == id) {
            Some(r) => r.1 = r.1.saturating_add(bytes),
            None => q.reads.push((id, bytes)),
        }
    }
    fn abort_fetch(&mut self, id: w::RequestId) {
        let mut q = self.out();
        let before = q.fetches.len();
        q.fetches.retain(|f| f.0 != id);
        if q.fetches.len() == before && q.used.aborts + q.aborts.len() < MAX_QUEUED {
            q.aborts.push(id);
        }
    }

    fn ws_open(&mut self, request: w::WsOpen) -> Option<w::WsId> {
        let mut q = self.out();
        if q.used.ws + q.ws.len() >= MAX_QUEUED {
            return None;
        }
        // Numeros de 32 bits: son los del protocolo.
        q.next_ws = (q.next_ws + 1) & 0xFFFF_FFFF;
        let id = q.next_ws.max(1);
        q.ws.push(WsOp::Open(id, request));
        Some(id)
    }
    fn ws_send(&mut self, id: w::WsId, data: w::WsData) {
        // Sin tope: `send` ya cierra la conexion a la vista si pasa de lo que puede tener
        // pendiente, y lo admitido ya esta contado en `bufferedAmount`.
        self.out().ws.push(WsOp::Send(id, data));
    }
    fn ws_close(&mut self, id: w::WsId, code: Option<u16>, reason: &str) {
        self.out().ws.push(WsOp::Close(id, code, reason.to_string()));
    }
    fn ws_abort(&mut self, id: w::WsId) {
        self.out().ws.push(WsOp::Abort(id));
    }

    fn navigate(&mut self, request: w::NavigationRequest) {
        let mut q = self.out();
        if q.used.navigations + q.navigations.len() < 16 {
            q.navigations.push(request);
        }
    }
    fn navigate_blank(&mut self, navigation: w::BlankNavigation) {
        let mut q = self.out();
        if q.used.blank_navigations + q.blank_navigations.len() < 16 {
            q.blank_navigations.push(navigation);
        }
    }
    fn reveal_blank(&mut self, chain: &[w::FrameStep], node: NodeId, block: &str) {
        let mut q = self.q.borrow_mut();
        if q.blank_reveals.len() < 64 {
            q.blank_reveals.push((chain.to_vec(), node, block.to_string()));
            q.scrolled = true;
        }
    }
    fn reload(&mut self) {
        self.out().reload = true;
    }
    fn form_submitted(&mut self, form: NodeId) {
        let mut q = self.q.borrow_mut();
        if q.submitted.len() < 16 {
            q.submitted.push(form);
        }
    }
    fn post_message(&mut self, target: w::WindowRef, target_origin: &str, data: Vec<u8>, ports: Vec<(u64, u64)>) {
        // Se decide al mandarlo: lo mandado antes de quitar el marco sale, lo que mande despues
        // quien conservo la ventana, no.
        if self.navigable_gone() {
            return;
        }
        self.out().messages.push(Outgoing::Window(target, target_origin.to_string(), data, ports));
    }
    fn focus_wanted(&mut self, node: Option<NodeId>) {
        self.out().messages.push(Outgoing::Focus(node));
    }
    fn popup_host(&mut self, key: u32) -> Option<Box<dyn w::Host>> {
        let clock = Rc::new(Clock { start: self.clock.start, time: self.clock.time.clone(), held: Cell::new(None) });
        let parts = Parts(Rc::default(), Rc::default(), Seat::default(), clock, Popups::default(), Slot::default());
        let Parts(view, q, seat, clock, popups, slot) = parts.clone();
        let (services, waker, fonts, kit) = (self.services.clone(), self.waker.clone(), self.fonts.clone(), self.kit.clone());
        let audio_thread = self.audio_thread;
        self.popups.borrow_mut().push((key, parts));
        Some(Box::new(Bridge { view, q, seat, services, clock, waker, threads: None, kit, fonts, audio_thread, popups, slot: Some(slot) }))
    }

    fn window_op(&mut self, op: w::WindowOp) {
        let mut q = self.out();
        if matches!(op, w::WindowOp::Open { .. }) && q.navigations_first.is_none() {
            (q.navigations_first, q.csp_first) = (Some(q.navigations.len()), Some(q.csp.len()));
        }
        q.messages.push(Outgoing::Op(op));
    }
    fn port_message(&mut self, port: u64, data: Vec<u8>, ports: Vec<(u64, u64)>) {
        self.out().messages.push(Outgoing::Port(port, data, ports));
    }
    fn port_close(&mut self, port: u64) {
        self.out().messages.push(Outgoing::Close(port));
    }
    fn shared_worker(&mut self, request: w::SharedWorkerRequest) -> bool {
        self.out().messages.push(Outgoing::SharedWorker(Box::new(request)));
        true
    }
    fn shared_worker_closed(&mut self, failed: bool) {
        self.out().messages.push(Outgoing::SharedWorkerClosed(failed));
    }
    fn idb_send(&mut self, ctx: u32, data: Vec<u8>) {
        self.out().idb.push((ctx, data));
    }
    fn cache_send(&mut self, ctx: u32, data: Vec<u8>) {
        self.out().cache.push((ctx, data));
    }
    fn coord_send(&mut self, ctx: u32, op: w::CoordOp) {
        // HTML: un `BroadcastChannel` de un documento sin contexto de navegacion no manda nada.
        if matches!(op, w::CoordOp::Post { .. }) && self.navigable_gone() {
            return;
        }
        self.out().coord.push((ctx, op));
    }
    fn sw_send(&mut self, ctx: u32, data: Vec<u8>) {
        self.out().messages.push(Outgoing::ServiceWorker(ctx, data));
    }
    fn navigate_window(&mut self, target: w::WindowRef, url: &str, replace: bool, user_gesture: bool) {
        let mut q = self.out();
        if q.used.window_navs + q.window_navs.len() < 16 {
            q.window_navs.push((target, url.to_string(), replace, user_gesture));
        }
    }
    fn history_update(&mut self, update: w::HistoryUpdate) {
        let mut q = self.out();
        // De una rafaga de cambios solo interesa el ultimo que no reemplaza y el estado final. Con
        // la lista llena tambien se pisa el ultimo: la URL que queda es la del documento.
        let full = q.used.history + q.history.len() >= 64;
        match q.history.last_mut() {
            Some(last) if update.replace || full => {
                let replace = last.replace;
                let left_at = if update.replace { last.left_at } else { update.left_at };
                *last = w::HistoryUpdate { replace, left_at, ..update };
            }
            _ => {
                // Llena y con lo anterior ya apartado: sale como reemplazo de su entrada.
                let update = w::HistoryUpdate { replace: update.replace || full, ..update };
                if !update.replace
                    && let Some(t) = q.title.take()
                {
                    let at = q.history.len();
                    q.history_titles.push((at, t));
                }
                q.history.push(update);
            }
        }
    }
    fn history_command(&mut self, command: w::HistoryCommand) {
        let mut q = self.out();
        // `window.stop()`: lo pedido antes a otro documento ya no sale.
        if matches!(command, w::HistoryCommand::Stop) {
            if let Some((order, _)) = self.seat.borrow().as_ref() {
                order.stop(&self.q);
            }
            q.drop_navigations();
            if q.used.stops + q.stops.len() < MAX_STOPS {
                let mut stops = std::mem::take(&mut q.stops);
                stops.push(q.take());
                q.stops = stops;
            }
        }
        if q.used.history_commands + q.history_commands.len() < 64 {
            q.history_commands.push(command);
        }
    }
    fn history_list(&mut self) -> w::HistoryList {
        let alone = w::HistoryList { length: 1, ..Default::default() };
        if self.asleep() {
            return alone;
        }
        self.services(alone, |s| s.history_list())
    }
    fn history_go(&mut self, delta: i32) {
        let mut q = self.out();
        if q.used.go + q.go.len() < 16 {
            q.go.push(delta);
        }
    }
    fn history_length(&mut self) -> u32 {
        if self.asleep() {
            return 1;
        }
        self.services(1, |s| s.history_length())
    }

    fn storage_get(&mut self, kind: w::StorageKind, key: &str) -> Result<Option<String>, w::StorageError> {
        match self.storage(kind, StorageOp::Get(key))? {
            StorageReply::Value(v) => Ok(v),
            _ => Ok(None),
        }
    }
    fn storage_set(&mut self, kind: w::StorageKind, key: &str, value: &str) -> Result<(), w::StorageError> {
        self.storage(kind, StorageOp::Set(key, value)).map(|_| ())
    }
    fn storage_remove(&mut self, kind: w::StorageKind, key: &str) -> Result<(), w::StorageError> {
        self.storage(kind, StorageOp::Remove(key)).map(|_| ())
    }
    fn storage_clear(&mut self, kind: w::StorageKind) -> Result<(), w::StorageError> {
        self.storage(kind, StorageOp::Clear).map(|_| ())
    }
    fn storage_keys(&mut self, kind: w::StorageKind) -> Result<Vec<String>, w::StorageError> {
        match self.storage(kind, StorageOp::Keys)? {
            StorageReply::Keys(k) => Ok(k),
            _ => Ok(Vec::new()),
        }
    }
    fn cookie_get(&mut self) -> String {
        self.services(String::new(), |s| s.cookies())
    }
    fn cookie_set(&mut self, cookie: &str) {
        self.services((), |s| s.set_cookie(cookie));
    }
    fn has_storage_access(&mut self) -> bool {
        self.services(false, |s| s.storage_access())
    }
    fn request_storage_access(&mut self, id: u32) -> Option<bool> {
        self.services(Some(false), |s| s.request_storage_access(id))
    }
    fn fullscreen_allowed(&mut self) -> bool {
        self.services(false, |s| s.fullscreen_allowed())
    }
    fn picture_in_picture_allowed(&mut self) -> bool {
        self.services(false, |s| s.picture_in_picture_allowed())
    }
    fn picture_in_picture(&mut self, _doc: &Document, node: NodeId, on: bool) {
        self.view((), |v, _| v.shared.media.borrow_mut().pip_asked(node, on));
    }
    fn picture_in_picture_element(&mut self, doc: &Document, target: Option<NodeId>) {
        self.view((), |v, _| v.set_picture_in_picture(doc, target));
    }
    fn passkeys(&mut self) -> bool {
        self.services(false, |s| s.passkeys())
    }
    fn document_pip(&mut self) -> bool {
        self.services(false, |s| s.document_pip())
    }
    fn devices(&mut self) -> bool {
        self.services(false, |s| s.devices())
    }
    fn device_allowed(&mut self, what: w::devices::Policy) -> bool {
        self.services(false, |s| s.device_allowed(what))
    }
    fn device_send(&mut self, op: w::devices::DeviceOp) {
        let mut q = self.out();
        // La API no deja mas peticiones que estas.
        if q.used.devices + q.devices.len() < MAX_QUEUED {
            q.devices.push(op);
        }
    }
    fn video_codecs(&mut self) -> bool {
        self.services(false, |s| s.video_codecs())
    }
    fn video_decodes(&mut self) -> bool {
        self.gpu_formats().has(sillar_media::mime::codec::H264)
    }
    fn codec_send(&mut self, decoder: u32, op: w::codecs::CodecOp) {
        // Lo acota la API: pocos trozos sin admitir y un aviso por fotograma.
        self.out().codecs.push((decoder, op));
    }
    fn credentials_send(&mut self, op: w::credentials::CredentialsOp) {
        let mut q = self.out();
        // La API no deja mas peticiones sin contestar que estas.
        if q.used.credentials + q.credentials.len() < MAX_QUEUED {
            q.credentials.push(op);
        }
    }
    fn capture(&mut self) -> bool {
        self.services(false, |s| s.capture())
    }
    fn capture_streams(&mut self) -> bool {
        self.services(false, |s| s.capture_streams())
    }
    fn no_camera(&mut self) -> bool {
        cfg!(target_os = "linux")
    }
    fn set_capturing(&mut self, on: bool) {
        self.view((), |v, _| v.shared.media.borrow_mut().capturing = on);
    }
    fn capture_send(&mut self, op: w::capture::CaptureOp) {
        let mut q = self.out();
        // La API no deja mas peticiones sin contestar que estas.
        if q.used.capture + q.capture.len() < MAX_QUEUED {
            q.capture.push(op);
        }
    }
    fn fullscreen(&mut self, id: u32, on: bool) {
        let mut q = self.out();
        if q.used.fullscreen + q.fullscreen.len() < MAX_QUEUED {
            q.fullscreen.push((id, on));
        }
    }
    fn fullscreen_stack(&mut self, doc: &Document, stack: &[NodeId]) {
        self.view((), |v, _| v.set_fullscreen(doc, stack));
    }
    fn pointer_lock(&mut self, id: u32, on: bool, unadjusted: bool) {
        let mut q = self.out();
        if q.used.pointer_lock + q.pointer_lock.len() < MAX_QUEUED {
            q.pointer_lock.push((id, on, unadjusted));
        }
    }
    fn pointer_locked(&mut self, _doc: &Document, target: Option<NodeId>) {
        self.view((), |v, _| v.ui.pointer_lock = target);
    }
    fn frame_removed(&mut self, frame: u32) {
        let mut q = self.out();
        if q.used.frames_removed + q.frames_removed.len() < MAX_QUEUED {
            q.frames_removed.push(frame);
        }
    }
    fn frame_fullscreen_exit(&mut self, frame: u32) {
        let mut q = self.out();
        if q.used.frame_exits + q.frame_exits.len() < MAX_QUEUED {
            q.frame_exits.push(frame);
        }
    }
    fn clipboard_allowed(&mut self, write: bool) -> bool {
        self.services(false, |s| s.clipboard_allowed(write))
    }
    fn clipboard_write(&mut self, request: u32, data: w::ClipboardData) -> bool {
        crate::clipboard::from_web(data).is_some_and(|c| self.out().clipboard(ClipboardOp::Write(request, c)))
    }
    fn clipboard_read(&mut self, request: u32, image: bool) -> bool {
        self.out().clipboard(ClipboardOp::Read(request, image))
    }
    fn permission_state(&mut self, what: sillar_webapi::Permission) -> Option<bool> {
        self.services(None, |s| s.permission_state(what))
    }
    fn permission_allowed(&mut self, what: sillar_webapi::Permission) -> Option<bool> {
        self.services(None, |s| s.permission_allowed(what))
    }
    fn request_permission(&mut self, what: sillar_webapi::Permission, id: u32) -> Option<bool> {
        if self.asleep() {
            return Some(false);
        }
        self.services(Some(false), |s| s.request_permission(what, id))
    }

    fn title_changed(&mut self, title: &str) {
        self.out().title = Some(title.to_string());
    }
    fn request_animation_frame(&mut self) {
        self.q.borrow_mut().frame = true;
    }
    fn transition_pseudo(&mut self, text: &str) -> Option<PseudoElement> {
        self.view(None, |v, _| v.styles.transition_pseudo(text))
    }
    fn transition_pseudo_text(&mut self, pseudo: PseudoElement) -> Option<String> {
        self.view(None, |v, _| v.styles.transition_pseudo_text(pseudo))
    }
    fn css_animations(&mut self, doc: &Document, target: Option<NodeId>, subtree: bool) -> Vec<w::CssAnimation> {
        self.view(Vec::new(), |v, now| v.css_animations(doc, target, subtree, now))
    }
    fn css_animation(&mut self, doc: &Document, id: u64) -> Option<w::CssAnimation> {
        self.view(None, |v, now| v.css_animation(doc, id, now))
    }
    fn timeline_sample(&mut self, doc: &Document, timeline: &w::TimelineRef, range: &w::TimelineRange) -> w::TimelineSample {
        self.view(Default::default(), |v, now| v.timeline_sample(doc, timeline, range, now))
    }
    fn css_timeline(&mut self, doc: &Document, id: u64) -> Option<w::TimelineRef> {
        self.view(None, |v, now| v.css_timeline(doc, id, now))
    }
    fn css_keyframes(&mut self, doc: &Document, id: u64) -> Vec<w::CssKeyframe> {
        self.view(Vec::new(), |v, now| v.css_keyframes(doc, id, now))
    }
    fn css_control(&mut self, doc: &Document, id: u64, control: w::CssControl) -> Option<u32> {
        self.view(None, |v, now| v.css_control(doc, id, control, now))
    }
    fn script_animation(&mut self, doc: &Document, node: NodeId, id: u64, animation: Option<&w::ScriptAnimation>) {
        self.view((), |v, now| v.script_animation(doc, node, id, animation, now));
    }

    fn show_picker(&mut self, _: &Document, node: NodeId) {
        self.q.borrow_mut().picker = Some(node);
    }

    fn vectors_changed(&mut self) {
        self.view((), |v, _| v.canvas.stale = true);
    }

    fn report_invalid(&mut self, doc: &Document, node: NodeId) {
        self.view((), |v, _| {
            let (touched, why) = v.shared.forms.borrow_mut().report(doc, node);
            touched.into_iter().for_each(|c| v.control_changed(doc, c));
            v.bubble = why.map(|w| (node, w));
            v.canvas.stale = true;
        });
    }

    fn focus_changed(&mut self, doc: &Document, node: Option<NodeId>) {
        self.q.borrow_mut().focus = Some(node);
        let q = self.q.clone();
        self.view((), |v, _| {
            let left = v.ui.focus.filter(|old| Some(*old) != node);
            if let Some(old) = left.filter(|o| matches!(v.shared.forms.borrow().kind(*o), Some(crate::forms::Kind::Moment(_)))) {
                q.borrow_mut().left_moments.push(old);
            }
            let text = node.is_some_and(|n| v.shared.forms.borrow().kind(n).is_some_and(crate::forms::Kind::is_text));
            let visible = text || (v.ui.focus_visible && v.ui.focus.is_some());
            v.set_focus(doc, node, visible);
        });
    }
    fn view_transition(&mut self, doc: &Document, request: w::view_transition::ViewTransitionRequest) {
        self.view((), |v, _| v.transition_request(doc, request));
    }
    fn has_focus(&mut self) -> bool {
        self.view(true, |v, _| v.ui.window_focus)
    }
    fn interaction_state(&self, node: NodeId) -> StateFlags {
        let Ok(slot) = self.view.try_borrow() else { return StateFlags::NONE };
        let Some(v) = slot.as_deref() else { return StateFlags::NONE };
        let mut f = StateFlags::NONE;
        if v.ui.hover.contains(&node) {
            f = f | StateFlags::HOVER;
        }
        if v.ui.active.contains(&node) {
            f = f | StateFlags::ACTIVE;
        }
        if v.ui.target == Some(node) {
            f = f | StateFlags::TARGET;
        }
        if v.ui.focus == Some(node) && v.ui.focus_visible {
            f = f | StateFlags::FOCUS_VISIBLE;
        }
        f
    }

    fn random_bytes(&mut self, out: &mut [u8]) {
        self.services((), |s| s.random_bytes(out));
    }
    fn canvas_backend(&mut self) -> Option<Box<dyn w::CanvasBackend>> {
        Some(Box::new(crate::canvas2d::GfxCanvas::new(self.kit()?)))
    }
    fn canvas_text(&mut self, doc: &Document, font: &w::FontSpec, text: &str) {
        let Some(kit) = self.kit() else { return };
        self.view((), |v, now| v.canvas_text(&kit, doc, font, text, now));
    }
    fn gl_scope(&mut self) -> (u32, u64) {
        self.services((0, 0), |s| s.gl_scope())
    }
    fn gl_still(&mut self, ctx: u32) -> Option<w::GlPixels> {
        self.services(None, |s| s.gl_still(ctx))
    }
    fn webgl_backend(&mut self) -> Option<Box<dyn w::WebGlBackend>> {
        self.services(None, |s| s.webgl_backend())
    }
    fn webgl2_enabled(&mut self) -> bool {
        self.services(false, |s| s.webgl2_enabled())
    }
    fn service_workers(&mut self) -> bool {
        self.services(false, |s| s.service_workers())
    }
    fn video_player(&mut self, doc: &Document, node: NodeId) -> Option<(u32, u32, u32)> {
        self.view(None, |v, _| {
            if !doc.element(node).is_some_and(|e| e.is_html("video")) {
                return None;
            }
            let m = v.shared.media.borrow();
            if !m.origin_clean(node) {
                return None;
            }
            // La textura lleva los pixeles del fotograma tal cual.
            let (width, height) = m.frame_size(node).unwrap_or_default();
            Some((m.gpu_player(node)?, width, height))
        })
    }
    fn image_bitmap(&mut self, doc: &Document, node: NodeId) -> Option<w::ImageSource> {
        // Video decodificado en la GPU: su fotograma lo lee el navegador del proceso de GPU. Con
        // video por software no se pregunta (ida y vuelta sincrona para nada).
        // Los de otro origen tambien se dibujan (como por software y en Chrome): lo que los protege
        // es que el lienzo queda contaminado.
        let player =
            self.view(None, |v, _| if doc.element(node).is_some_and(|e| e.is_html("video")) { v.shared.media.borrow().gpu_player(node) } else { None });
        let gpu = player.and_then(|p| self.services(None, |s| s.video_frame(p)));
        self.view(None, |v, _| {
            let e = doc.element(node)?;
            // Limpia o no segun la respuesta que trajo los pixeles (modo con que se pidio,
            // redirecciones y origen real del documento), no segun el `crossorigin` de ahora.
            if e.is_html("video") {
                let clean = v.shared.media.borrow().origin_clean(node);
                if let Some((w, h, px)) = gpu {
                    return Some(w::ImageSource { bitmap: w::Bitmap::new(w, h, px.into())?, clean });
                }
                let img = v.shared.media.borrow_mut().picture(node, f32::MAX)?;
                return Some(w::ImageSource { bitmap: w::Bitmap::new(img.width, img.height, img.data.clone())?, clean });
            }
            let key = v.script_picture(doc, node)?;
            let clean = v.shared.images.borrow().origin_clean(&key);
            let b = v.shared.images.borrow_mut().natural_bitmap(&key)?;
            Some(w::ImageSource { bitmap: w::Bitmap::new(b.width, b.height, b.data.clone())?, clean })
        })
    }
    fn video_tainted(&mut self, doc: &Document, node: NodeId) -> bool {
        self.view(false, |v, _| doc.element(node).is_some_and(|e| e.is_html("video")) && v.shared.media.borrow().tainted(node))
    }
    fn canvas_frame(&mut self, _doc: &Document, node: NodeId, frame: Option<w::Bitmap>) {
        let mut q = self.q.borrow_mut();
        q.canvases.retain(|c| c.0 != node);
        if q.canvases.len() < MAX_QUEUED {
            q.canvases.push((node, frame));
        }
    }
    fn gl_layers(&mut self) -> bool {
        self.view(false, |v, _| v.env.gl_overlay)
    }
    fn canvas_layer(&mut self, _doc: &Document, node: NodeId, layer: Option<w::CanvasLayer>) {
        let mut q = self.q.borrow_mut();
        q.canvas_layers.retain(|c| c.0 != node);
        if q.canvas_layers.len() < MAX_QUEUED {
            q.canvas_layers.push((node, layer));
        }
    }
    fn decode_image(&mut self, bytes: &[u8]) -> Option<w::Bitmap> {
        crate::canvas2d::decode(bytes)
    }
    fn keeps_image(&mut self, doc: &Document, node: NodeId) -> bool {
        self.view(false, |v, _| v.keeps_picture(doc, node))
    }
    fn offload(&mut self, id: u32, work: w::CanvasWork) -> Result<(), w::CanvasWork> {
        let mut work = Some(work);
        self.view((), |v, _| v.offload_canvas(id, &mut work));
        work.map_or(Ok(()), Err)
    }
    fn decode_element(&mut self, doc: &Document, node: NodeId) -> bool {
        self.view(false, |v, _| v.decode_element(doc, node))
    }
    fn file_choose(&mut self, multiple: bool, directory: bool, accept: &str) -> Option<u32> {
        self.services(None, |s| s.file_choose(multiple, directory, accept))
    }
    fn file_read(&mut self, file: u64, offset: u64, len: u32) -> Option<u32> {
        self.services(None, |s| s.file_read(file, offset, len))
    }
    fn file_system(&mut self) -> bool {
        self.services(false, |s| s.file_system())
    }
    fn private_files(&mut self) -> bool {
        self.services(false, |s| s.thread_files().is_some_and(|f| f.private_files()))
    }
    fn fs_call(&mut self, call: w::fsaccess::FsCall) -> Option<u32> {
        self.services(None, |s| s.fs_call(call))
    }
    fn file_read_now(&mut self, file: u64, offset: u64, len: u32) -> Option<Vec<u8>> {
        self.services(None, |s| s.thread_files())?.read(file, offset, len)
    }
    fn thread_services(&mut self) -> Option<std::sync::Arc<dyn w::ThreadServices>> {
        if self.threads.is_none() {
            let crypto = self.services(None, |s| s.thread_crypto())?;
            // El de los workers es aparte: las fuentes web del documento no son suyas.
            let gl = self.services(None, |s| s.thread_webgl());
            let formats = self.view(Default::default(), |v, _| v.shared.media.borrow().formats());
            let files = self.services(None, |s| s.thread_files());
            let cookies = self.services(None, |s| s.thread_cookies());
            self.threads = Some(std::sync::Arc::new(Threads {
                crypto,
                waker: self.waker.clone(),
                fonts: self.fonts.clone(),
                kit: crate::canvas2d::CanvasKit::new(self.fonts.clone()),
                gl,
                formats,
                files,
                cookies,
            }));
        }
        self.threads.clone()
    }
    fn digest(&mut self, algorithm: w::DigestAlgorithm, data: &[u8]) -> Option<Vec<u8>> {
        let alg = match algorithm {
            w::DigestAlgorithm::Sha1 => host::DigestAlg::Sha1,
            w::DigestAlgorithm::Sha256 => host::DigestAlg::Sha256,
            w::DigestAlgorithm::Sha384 => host::DigestAlg::Sha384,
            w::DigestAlgorithm::Sha512 => host::DigestAlg::Sha512,
        };
        self.services(None, |s| s.digest(alg, data))
    }

    fn text_tracks_changed(&mut self, doc: &Document, node: NodeId) {
        self.view((), |v, _| v.shared.media.borrow_mut().tracks_changed(doc, node));
    }
    fn video_frame_requested(&mut self, doc: &Document, node: NodeId) {
        self.view((), |v, _| v.shared.media.borrow_mut().frame_requested(doc, node));
    }
    fn media_state(&mut self, _doc: &Document, node: NodeId) -> Option<w::MediaState> {
        self.view(None, |v, _| v.shared.media.borrow().state(node))
    }
    fn media_ranges(&mut self, _doc: &Document, node: NodeId, kind: w::MediaRanges) -> Vec<(f64, f64)> {
        self.view(Vec::new(), |v, _| v.shared.media.borrow().ranges(node, kind))
    }
    fn media_action(&mut self, doc: &Document, node: NodeId, action: w::MediaAction) -> bool {
        self.view(true, |v, _| {
            let base = v.shared.base();
            v.canvas.stale = true;
            v.shared.media.borrow_mut().action(doc, node, &base, action)
        })
    }
    fn can_play_type(&mut self, mime: &str) -> &'static str {
        if sillar_media::mime::depends_on_gpu(mime) {
            return self.gpu_formats().can_play_type(mime);
        }
        self.view("", |v, _| v.shared.media.borrow().formats().can_play_type(mime))
    }
    fn mse_webm(&mut self, mime: &str) -> bool {
        // Solo VP9 depende del proceso de GPU: Opus responde sin esperarlo.
        if sillar_media::mime::webm_depends_on_gpu(mime) {
            return self.gpu_formats().mse_webm(mime);
        }
        self.view(false, |v, _| v.shared.media.borrow().formats().mse_webm(mime))
    }
    fn media_source(&mut self, doc: &Document, node: NodeId, request: w::MseRequest) {
        self.view((), |v, _| {
            let base = v.shared.base();
            v.canvas.stale = true;
            v.shared.media.borrow_mut().media_source(doc, node, &base, request);
        })
    }

    fn node_inserted(&mut self, doc: &Document, node: NodeId) {
        self.view((), |v, _| {
            v.node_inserted(doc, node);
            v.await_pictures(doc, node);
        });
        // Sin tope: el elemento que se quedara fuera no cargaria ni se ejecutaria nunca.
        self.q.borrow_mut().resources.push(node);
    }
    fn node_removed(&mut self, doc: &Document, parent: NodeId, node: NodeId, prev: Option<NodeId>, next: Option<NodeId>) {
        self.view((), |v, _| v.node_removed(doc, parent, node, prev, next));
        let mut q = self.q.borrow_mut();
        q.removed = true;
        q.texts.push(parent);
    }
    fn attribute_changed(&mut self, doc: &Document, node: NodeId, name: &str, old: Option<&str>) {
        if name.is_empty() {
            // Cambio de estado de un control (valor, marca, opcion elegida).
            self.view((), |v, _| v.control_noted(doc, node));
            let mut q = self.q.borrow_mut();
            // Sin tope: el que se quedara fuera ensenaria (y mandaria al teclear) su valor viejo.
            if q.controls.last() != Some(&node) {
                q.controls.push(node);
            }
            return;
        }
        if name == "src" || name == "srcdoc" {
            let mut q = self.q.borrow_mut();
            let e = (node, name == "srcdoc", doc.is_connected(node));
            if q.sources_set.last() != Some(&e) && doc.element(node).is_some_and(crate::frames::is_frame) {
                q.sources_set.push(e);
            }
        }
        if name == "sandbox" {
            let mut q = self.q.borrow_mut();
            if q.sandboxes_set.last() != Some(&node) && doc.element(node).is_some_and(|e| e.is_html("iframe")) {
                q.sandboxes_set.push(node);
            }
        }
        if name == "style" {
            self.q.borrow_mut().style_attrs.push(node);
        }
        self.view((), |v, _| v.attribute_changed(doc, node, name, old));
    }
    fn cssom_style(&mut self, node: NodeId, text: &str) {
        self.view((), |v, _| v.styles.admit_style_attr(node, Some(text)));
    }
    fn style_attr_applied(&mut self, doc: &Document, node: NodeId) -> bool {
        let text = doc.attr(node, "style").unwrap_or("");
        self.view(true, |v, _| v.styles.style_attr_admitted(node, text))
    }
    fn text_changed(&mut self, doc: &Document, parent: NodeId) {
        self.view((), |v, _| v.text_changed(doc, parent));
        let mut q = self.q.borrow_mut();
        if q.texts.last() != Some(&parent) {
            q.texts.push(parent);
        }
    }
    fn csp_added(&mut self, doc: &Document, header: &str) {
        // Los estilos se calculan tambien a mitad del script: la vista la sabe ya; el resto, al
        // atender la cola.
        let policies = sillar_webapi::CspPolicy::parse_list(header);
        self.view((), |v, _| v.add_style_csp(doc, &policies));
        self.q.borrow_mut().csp.push(header.to_string());
    }
    fn blank_changed(&mut self) {
        self.q.borrow_mut().blank = true;
    }
    fn open_frame_view(
        &mut self,
        chain: &[w::FrameStep],
        outer: &Document,
        step: w::FrameStep,
        inner: &Document,
        policies: &[w::CspPolicy],
        paint: bool,
    ) -> bool {
        self.open_frame(chain, outer, step, inner, policies, paint)
    }
    fn frame_content_changed(&mut self) {
        self.view((), |v, _| v.blank.changed());
    }
    fn frame_view(&mut self, chain: &[w::FrameStep], f: &mut dyn FnMut(&mut dyn w::FrameView)) {
        self.with_frame(chain, f);
    }
    fn close_frame_view(&mut self, chain: &[w::FrameStep], step: w::FrameStep) {
        self.close_frame(chain, step);
    }
    fn resource_element_changed(&mut self, doc: &Document, node: NodeId) {
        if doc.element(node).is_some_and(|e| e.is_style()) {
            self.view((), |v, _| v.style_changed(doc, node));
        }
        self.q.borrow_mut().resources.push(node);
    }
}

// --- Eventos del usuario ---

fn mods(m: host::Modifiers) -> w::Modifiers {
    w::Modifiers { ctrl: m.ctrl, shift: m.shift, alt: m.alt, meta: m.meta }
}

/// Pone en un suceso de teclado donde esta la tecla (`code`, `location`) y si se repite. `down` es
/// la tecla pulsada, de la que es un `keypress`; `detail`, lo de `InputEvent::KeyDetail`.
pub(crate) fn keyed(mut ev: w::TrustedEvent, down: Option<(Key, u16)>, (scancode, again): (u16, bool), shift: bool) -> w::TrustedEvent {
    if let w::TrustedEvent::Keyboard { kind, code, location, repeat, .. } = &mut ev {
        if kind == "keypress" {
            let Some((key, vk)) = down else { return ev };
            *code = key_names(key, vk, shift).1;
        }
        if let Some(physical) = scan_code(scancode) {
            *code = physical.into();
        }
        *location = match code.as_str() {
            "ShiftLeft" | "ControlLeft" | "AltLeft" | "MetaLeft" => 1,
            "ShiftRight" | "ControlRight" | "AltRight" | "MetaRight" => 2,
            c if c.starts_with("Numpad") => 3,
            _ => 0,
        };
        *repeat = again;
    }
    ev
}

/// `code` por la posicion fisica de la tecla, que no depende de la distribucion (codigos de
/// exploracion del juego 1; el bit 8 marca las extendidas). `None` sin codigo o si no esta.
fn scan_code(scan: u16) -> Option<&'static str> {
    const PLAIN: &str = "Escape Digit1 Digit2 Digit3 Digit4 Digit5 Digit6 Digit7 Digit8 Digit9 Digit0 Minus Equal Backspace Tab \
        KeyQ KeyW KeyE KeyR KeyT KeyY KeyU KeyI KeyO KeyP BracketLeft BracketRight Enter ControlLeft KeyA KeyS KeyD KeyF KeyG KeyH \
        KeyJ KeyK KeyL Semicolon Quote Backquote ShiftLeft Backslash KeyZ KeyX KeyC KeyV KeyB KeyN KeyM Comma Period Slash ShiftRight \
        NumpadMultiply AltLeft Space CapsLock F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 Pause ScrollLock Numpad7 Numpad8 Numpad9 NumpadSubtract \
        Numpad4 Numpad5 Numpad6 NumpadAdd Numpad1 Numpad2 Numpad3 Numpad0 NumpadDecimal - - IntlBackslash F11 F12";
    Some(match scan {
        1..=0x58 => PLAIN.split_ascii_whitespace().nth(usize::from(scan) - 1).filter(|c| *c != "-")?,
        0x11C => "NumpadEnter",
        0x11D => "ControlRight",
        0x135 => "NumpadDivide",
        0x137 => "PrintScreen",
        0x138 => "AltRight",
        0x145 => "NumLock",
        0x147 => "Home",
        0x148 => "ArrowUp",
        0x149 => "PageUp",
        0x14B => "ArrowLeft",
        0x14D => "ArrowRight",
        0x14F => "End",
        0x150 => "ArrowDown",
        0x151 => "PageDown",
        0x152 => "Insert",
        0x153 => "Delete",
        0x15B => "MetaLeft",
        0x15C => "MetaRight",
        0x15D => "ContextMenu",
        _ => return None,
    })
}

/// `KeyboardEvent.key`, `.code` y `keyCode` de una tecla. `vk` es el codigo virtual de
/// Windows; las letras y cifras se nombran por el, con la distribucion de teclado de EE. UU.
/// para el resto de signos.
fn key_names(key: Key, vk: u16, shift: bool) -> (String, String, u32) {
    let named = |k: &str, code: &str, kc: u32| (k.to_string(), code.to_string(), kc);
    match key {
        Key::Tab => named("Tab", "Tab", 9),
        Key::Enter => named("Enter", "Enter", 13),
        Key::Escape => named("Escape", "Escape", 27),
        Key::Space => named(" ", "Space", 32),
        Key::Backspace => named("Backspace", "Backspace", 8),
        Key::Delete => named("Delete", "Delete", 46),
        Key::Left => named("ArrowLeft", "ArrowLeft", 37),
        Key::Right => named("ArrowRight", "ArrowRight", 39),
        Key::Up => named("ArrowUp", "ArrowUp", 38),
        Key::Down => named("ArrowDown", "ArrowDown", 40),
        Key::Home => named("Home", "Home", 36),
        Key::End => named("End", "End", 35),
        Key::PageUp => named("PageUp", "PageUp", 33),
        Key::PageDown => named("PageDown", "PageDown", 34),
        Key::F4 => named("F4", "F4", 115),
        Key::Other => match vk {
            0x41..=0x5a => {
                let c = char::from(vk as u8);
                (if shift { c.to_string() } else { c.to_ascii_lowercase().to_string() }, format!("Key{c}"), u32::from(vk))
            }
            0x30..=0x39 => {
                let c = char::from(vk as u8);
                let k = if shift { [')', '!', '@', '#', '$', '%', '^', '&', '*', '('][usize::from(vk - 0x30)] } else { c };
                (k.to_string(), format!("Digit{c}"), u32::from(vk))
            }
            0x60..=0x69 => (char::from(b'0' + (vk - 0x60) as u8).to_string(), format!("Numpad{}", vk - 0x60), u32::from(vk)),
            0x70..=0x7b => (format!("F{}", vk - 0x6f), format!("F{}", vk - 0x6f), u32::from(vk)),
            0x10 => named("Shift", "ShiftLeft", 16),
            0x11 => named("Control", "ControlLeft", 17),
            0x12 => named("Alt", "AltLeft", 18),
            0x5b | 0x5c => named("Meta", "MetaLeft", 91),
            0x14 => named("CapsLock", "CapsLock", 20),
            0xad => named("AudioVolumeMute", "AudioVolumeMute", 173),
            0xae => named("AudioVolumeDown", "AudioVolumeDown", 174),
            0xaf => named("AudioVolumeUp", "AudioVolumeUp", 175),
            0xb0 => named("MediaTrackNext", "MediaTrackNext", 176),
            0xb1 => named("MediaTrackPrevious", "MediaTrackPrevious", 177),
            0xb2 => named("MediaStop", "MediaStop", 178),
            0xb3 => named("MediaPlayPause", "MediaPlayPause", 179),
            // La tecla que se queda el IME.
            0xe5 => named("Process", "", 229),
            0x2d => named("Insert", "Insert", 45),
            0xba => named(if shift { ":" } else { ";" }, "Semicolon", 186),
            0xbb => named(if shift { "+" } else { "=" }, "Equal", 187),
            0xbc => named(if shift { "<" } else { "," }, "Comma", 188),
            0xbd => named(if shift { "_" } else { "-" }, "Minus", 189),
            0xbe => named(if shift { ">" } else { "." }, "Period", 190),
            0xbf => named(if shift { "?" } else { "/" }, "Slash", 191),
            0xc0 => named(if shift { "~" } else { "`" }, "Backquote", 192),
            0xdb => named(if shift { "{" } else { "[" }, "BracketLeft", 219),
            0xdc => named(if shift { "|" } else { "\\" }, "Backslash", 220),
            0xdd => named(if shift { "}" } else { "]" }, "BracketRight", 221),
            0xde => named(if shift { "\"" } else { "'" }, "Quote", 222),
            _ => named("Unidentified", "", u32::from(vk)),
        },
    }
}

/// Pone en `ev` cuanto se movio el raton, si es de los que lo dicen.
pub(crate) fn moved(mut ev: w::TrustedEvent, (x, y): (f32, f32)) -> w::TrustedEvent {
    use w::TrustedEvent as T;
    if let T::Mouse { kind, data } | T::Pointer { kind, data, .. } = &mut ev
        && matches!(kind.as_str(), "mousemove" | "pointermove")
    {
        (data.movement_x, data.movement_y) = (f64::from(x), f64::from(y));
    }
    ev
}

/// Pone en un suceso de raton o de puntero donde esta en la pantalla (`screen`, en DIP; `None`
/// sin ventana: la del documento) y, como Chrome, deja enteros los `MouseEvent`, `click`,
/// `auxclick` y `contextmenu`; los de puntero llevan decimales.
pub(crate) fn placed(mut ev: w::TrustedEvent, screen: Option<(f64, f64)>) -> w::TrustedEvent {
    use w::TrustedEvent as T;
    let (data, whole) = match &mut ev {
        T::Mouse { data, .. } | T::Wheel { data, .. } => (data, true),
        // El clic del teclado no viene de ningun sitio.
        T::Pointer { kind, data, pointer_id: 0.., .. } => (data, !kind.starts_with("pointer")),
        _ => return ev,
    };
    (data.screen_x, data.screen_y) = screen.unwrap_or((data.client_x, data.client_y));
    if whole {
        for v in [&mut data.client_x, &mut data.client_y, &mut data.screen_x, &mut data.screen_y] {
            *v = v.floor();
        }
    }
    ev
}

/// Traduce un evento del motor al de confianza que despacha la ventana. `m` son las teclas
/// modificadoras pulsadas y `left` si el boton izquierdo sigue abajo.
pub(crate) fn trusted(e: &DomEvent, m: host::Modifiers, buttons: u8) -> w::TrustedEvent {
    use w::TrustedEvent as T;
    let mouse = |x: f32, y: f32, button: u8, clicks: u8, related: Option<NodeId>| w::MouseData {
        client_x: f64::from(x),
        client_y: f64::from(y),
        screen_x: f64::from(x),
        screen_y: f64::from(y),
        button: i16::from(button),
        buttons: u16::from(buttons),
        detail: i32::from(clicks),
        modifiers: mods(m),
        related,
        ..w::MouseData::default()
    };
    let held = buttons != 0;
    match e {
        DomEvent::Mouse { kind, x, y, button, clicks } => {
            let data = mouse(*x, *y, *button, *clicks, None);
            let mut data = data;
            // Al moverse sin boton pulsado no hay boton (`which` 0; `PointerEvent.button` -1).
            if *kind == "pointermove" || (*kind == "mousemove" && !held) {
                data.button = -1;
            }
            // El clic del teclado, como el de `click()`, no viene de ningun puntero.
            if *kind == "click" && *clicks == 0 {
                return T::Pointer {
                    kind: (*kind).into(),
                    data: w::MouseData { modifiers: mods(m), ..Default::default() },
                    pointer_id: -1,
                    pointer_type: String::new(),
                    width: 1.0,
                    height: 1.0,
                    pressure: 0.0,
                    is_primary: false,
                };
            }
            if matches!(*kind, "click" | "auxclick" | "contextmenu") || kind.starts_with("pointer") {
                T::Pointer {
                    kind: (*kind).into(),
                    data,
                    pointer_id: 1,
                    pointer_type: "mouse".into(),
                    width: 1.0,
                    height: 1.0,
                    pressure: if held { 0.5 } else { 0.0 },
                    // `click`, `auxclick` y `contextmenu` no son de un puntero principal (Chrome).
                    is_primary: kind.starts_with("pointer"),
                }
            } else {
                T::Mouse { kind: (*kind).into(), data }
            }
        }
        DomEvent::Hover { kind, x, y, related } => {
            let mut data = mouse(*x, *y, 0, 0, *related);
            if kind.starts_with("pointer") {
                data.button = -1;
                let pressure = if held { 0.5 } else { 0.0 };
                let kind = (*kind).into();
                return T::Pointer { kind, data, pointer_id: 1, pointer_type: "mouse".into(), width: 1.0, height: 1.0, pressure, is_primary: true };
            }
            data.button = if held { 0 } else { -1 };
            T::Mouse { kind: (*kind).into(), data }
        }
        DomEvent::Wheel { x, y, dx, dy } => {
            let mut data = mouse(*x, *y, 0, 0, None);
            data.button = -1;
            T::Wheel { data, delta_x: f64::from(*dx), delta_y: f64::from(*dy), delta_z: 0.0, delta_mode: 0 }
        }
        DomEvent::Key { kind, key, vk } => {
            let (name, code, key_code) = key_names(*key, *vk, m.shift);
            T::Keyboard { kind: (*kind).into(), key: name, code, location: 0, repeat: false, is_composing: false, modifiers: mods(m), key_code, char_code: 0 }
        }
        DomEvent::KeyPress(c) => T::Keyboard {
            kind: "keypress".into(),
            key: if matches!(c, '\r' | '\n') { "Enter".into() } else { c.to_string() },
            code: if matches!(c, '\r' | '\n') { "Enter".into() } else { String::new() },
            location: 0,
            repeat: false,
            is_composing: false,
            modifiers: mods(m),
            key_code: *c as u32,
            char_code: *c as u32,
        },
        DomEvent::BeforeInput(text, input_type) | DomEvent::Inserted(text, input_type) => {
            // Al quitar, deshacer o partir la linea no hay texto que dar.
            // Lo compuesto lleva el texto de su `compositionupdate`, aunque este vacio.
            let composed = *input_type == "insertCompositionText";
            let data = (composed || !text.is_empty() && *input_type != "insertLineBreak").then(|| text.clone());
            let kind = if matches!(e, DomEvent::Inserted(..)) { "input" } else { "beforeinput" };
            T::Input { kind: kind.into(), data, input_type: (*input_type).into(), is_composing: composed }
        }
        DomEvent::TextInput(text) => T::Input { kind: "textInput".into(), data: Some(text.clone()), input_type: String::new(), is_composing: false },
        DomEvent::Composition(kind, text) => T::Input { kind: (*kind).into(), data: Some(text.clone()), input_type: String::new(), is_composing: false },
        DomEvent::Input("") => T::Simple { kind: "input".into(), bubbles: true, cancelable: false },
        DomEvent::Input(input_type) => T::Input { kind: "input".into(), data: None, input_type: (*input_type).into(), is_composing: false },
        // Al milisegundo, como lo dan los demas navegadores (0.1 y no 0.10000000149).
        DomEvent::Anim { kind, name, elapsed, pseudo, id } => {
            // Sin cero negativo.
            let elapsed = (f64::from(*elapsed) * 1000.0).round() / 1000.0 + 0.0;
            let pseudo = pseudo.map_or_else(String::new, |p| format!("::{}", p.name()));
            match kind.starts_with("transition") {
                true => T::Transition { kind: (*kind).into(), property: name.to_string(), elapsed, pseudo, animation: *id },
                false => T::Animation { kind: (*kind).into(), name: name.to_string(), elapsed, pseudo, animation: *id },
            }
        }
        DomEvent::BoxScroll(kind) => T::Simple { kind: (*kind).into(), bubbles: false, cancelable: false },
        DomEvent::Snap { kind, targets: [block, inline], document } => T::Snap { kind: (*kind).into(), block: *block, inline: *inline, bubbles: *document },
        DomEvent::Simple("input") => T::Input { kind: "input".into(), data: None, input_type: "insertText".into(), is_composing: false },
        DomEvent::Simple(kind) => {
            let bubbles = !matches!(*kind, "load" | "error" | "toggle");
            let cancelable = matches!(*kind, "submit" | "reset" | "selectstart");
            T::Simple { kind: (*kind).into(), bubbles, cancelable }
        }
    }
}

/// Peticion de un script en los terminos del anfitrion del motor.
pub(crate) fn fetch_request(r: &w::FetchRequest) -> host::FetchRequest {
    use host::{CacheMode as C, Credentials as K, RedirectMode as R, RequestMode as M};
    host::FetchRequest {
        url: r.url.clone(),
        destination: match r.destination {
            w::Destination::Script | w::Destination::Module => host::Destination::Script,
            w::Destination::AudioWorklet => host::Destination::AudioWorklet,
            w::Destination::Worker => host::Destination::Worker,
            w::Destination::Style => host::Destination::Style,
            w::Destination::Image => host::Destination::Image,
            w::Destination::Font => host::Destination::Font,
            w::Destination::Empty | w::Destination::Document => host::Destination::Empty,
        },
        mode: match r.mode.as_str() {
            "no-cors" => M::NoCors,
            "same-origin" => M::SameOrigin,
            "navigate" => M::Navigate,
            _ => M::Cors,
        },
        credentials: match r.credentials.as_str() {
            "omit" => K::Omit,
            "include" => K::Include,
            _ => K::SameOrigin,
        },
        referrer_policy: host::ReferrerPolicy::parse(&r.referrer.policy),
        referrer: r.referrer.source.clone(),
        integrity: r.integrity.clone(),
        method: r.method.clone(),
        headers: r.headers.clone(),
        body: r.body.clone(),
        files: r.files.clone(),
        opaque_origin: r.opaque_origin,
        cache: match r.cache.as_str() {
            "no-store" => C::NoStore,
            "reload" => C::Reload,
            "no-cache" => C::NoCache,
            "force-cache" => C::ForceCache,
            "only-if-cached" => C::OnlyIfCached,
            _ => C::Default,
        },
        redirect: match r.redirect.as_str() {
            "error" => R::Error,
            "manual" => R::Manual,
            _ => R::Follow,
        },
        keepalive: r.keepalive,
        worker: 0,
        paced: r.paced,
        priority: r.priority,
        progress: r.progress,
    }
}

/// Cabecera de respuesta tal como la ve el script.
pub fn response_head(h: &host::ResponseHead) -> w::ResponseHead {
    let mut headers = h.headers.clone();
    if !h.opaque && !h.content_type.is_empty() && !headers.iter().any(|x| x.0.eq_ignore_ascii_case("content-type")) {
        headers.push(("content-type".into(), h.content_type.clone()));
    }
    w::ResponseHead {
        url: h.url.clone(),
        status: h.status,
        status_text: h.status_text.clone(),
        headers,
        response_type: if h.opaque_redirect {
            "opaqueredirect"
        } else if h.opaque {
            "opaque"
        } else if h.cors {
            "cors"
        } else if h.constructed {
            "default"
        } else {
            "basic"
        }
        .into(),
        redirected: h.redirected,
    }
}

/// Nodos que un rango recorre para sus rectangulos: el primero tras su principio y el primero
/// que ya no esta dentro (`None`: hasta el final del documento).
fn range_walk(doc: &Document, start: (NodeId, u32), end: (NodeId, u32)) -> (Option<NodeId>, Option<NodeId>) {
    let point = |(n, o): (NodeId, u32)| {
        if doc.get(n).is_some_and(|x| x.as_text().is_some()) {
            return None;
        }
        doc.children(n).nth(o as usize).or_else(|| after(doc, n))
    };
    let first = if doc.get(start.0).is_some_and(|x| x.as_text().is_some()) { after(doc, start.0) } else { point(start) };
    let stop = if doc.get(end.0).is_some_and(|x| x.as_text().is_some()) { Some(end.0) } else { point(end) };
    (first, stop)
}

/// Siguiente nodo en orden de documento que no esta dentro de `n`.
fn after(doc: &Document, n: NodeId) -> Option<NodeId> {
    let mut x = n;
    loop {
        let node = doc.get(x)?;
        if let Some(s) = node.next_sibling() {
            return Some(s);
        }
        x = node.parent()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_dom_names() {
        assert_eq!(key_names(Key::Enter, 13, false), ("Enter".into(), "Enter".into(), 13));
        assert_eq!(key_names(Key::Other, 0x41, false), ("a".into(), "KeyA".into(), 65));
        assert_eq!(key_names(Key::Other, 0x41, true).0, "A");
        assert_eq!(key_names(Key::Other, 0x31, true).0, "!");
        assert_eq!(key_names(Key::Other, 0xbf, false), ("/".into(), "Slash".into(), 191));
        assert_eq!(key_names(Key::Other, 0x07, false).0, "Unidentified");
        assert_eq!(key_names(Key::Other, 0xb3, false), ("MediaPlayPause".into(), "MediaPlayPause".into(), 179));
    }

    #[test]
    fn utf16_offsets_map_to_bytes() {
        assert_eq!(utf16_to_byte("añ😀b", 0), 0);
        assert_eq!(utf16_to_byte("añ😀b", 2), 3);
        assert_eq!(utf16_to_byte("añ😀b", 4), 7);
        assert_eq!(utf16_to_byte("añ😀b", 99), 8);
    }
}
