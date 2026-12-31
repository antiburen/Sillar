//! Proceso renderer (en sandbox): un proceso por sitio, varias paginas por proceso.
//!
//! Hilos: el lector decodifica los mensajes del navegador (las respuestas de fuentes van
//! directas a [`fonts::FontReplies`]); el principal ejecuta los motores y graba lo que hay que
//! dibujar; el compositor ([`compositor`]) lo rasteriza, lo desplaza y lo lleva a la superficie
//! compartida sin depender del principal.

mod agents;
mod autofill;
use crate::clipboard;
mod dialogs;
pub use crate::engine;
use crate::files;
use crate::formats;
pub mod page;
mod print;
mod removed;
pub use crate::provisional;
mod sync_xhr;
mod transition;
use crate::{fonts, pdf_view, wasm_memory};
pub mod webgl;
mod zones;

use crate::abandon;
use crate::compositor::{self, Msg, Positions};
use crate::devices;
use crate::idle_gc::{self, Pace};
use crate::outbox::Outbox;
pub(crate) use crate::page_ctx::PageCtx;
use crate::passkeys;
use engine::{EngineFactory, EngineHost, EngineInit, Environment, PageEngine, ScriptContext};
use sillar_engine::host::WsNotice;
use sillar_protocol::{
    Bytes, ColorScheme, Credentials, DocumentId, InputEvent, PROTOCOL_VERSION, PageId, PlayerId, Rect, StorageChange, ToBrowser, ToRenderer, limits,
};
use sillar_sys::ipc::{Channel, IpcError, Limits};
use sillar_sys::sandbox;
use sillar_sys::wait;
use sillar_text::FontDb;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Motor que usa el ejecutable: `sillar-engine`, a traves de su adaptador.
pub const ENGINE: EngineFactory = page::create;

/// El de las pruebas automaticas que reproducen medios sin gesto del usuario, como Chrome con
/// `--autoplay-policy=no-user-gesture-required` (lo que hace wptrunner). El ejecutable no lo usa.
pub const ENGINE_AUTOPLAY: EngineFactory = page::create_with_autoplay;

/// Fotogramas en vuelo que puede tener una pagina sin que el compositor los muestre: espera
/// maxima antes de darlos por perdidos.
const COMMIT_TIMEOUT: Duration = Duration::from_millis(500);
/// Lo mas que se atienden mensajes seguidos antes de pasar por el motor y la pantalla.
const DRAIN_BUDGET: Duration = Duration::from_millis(12);
/// Lo mas que la entrada del usuario retrasa el fotograma y las tareas.
const INPUT_STARVATION: Duration = Duration::from_millis(100);
/// Presupuesto de fuentes cargadas en el renderer.
const FONT_BUDGET: usize = 48 << 20;
/// Espera maxima del mensaje `Init`.
const INIT_TIMEOUT: Duration = Duration::from_secs(30);
/// Cada cuanto dice el hilo del motor al navegador que sigue parado en algo que este tiene que
/// darle (ver [`still_waiting`]).
pub(crate) const WAIT_NOTICE: Duration = Duration::from_millis(500);

/// El hilo del motor sigue esperando una fuente, los formatos de medios o la GPU: el navegador no
/// lo cuenta como que la pagina no responde.
pub(crate) fn still_waiting(chan: &Channel) {
    let _ = chan.send(&ToBrowser::Waited {}.encode());
}

/// Limites del canal del lado del renderer.
pub fn channel_limits() -> Limits {
    Limits {
        max_message: limits::MAX_TO_RENDERER.max(limits::MAX_TO_BROWSER) + 1024,
        max_queued_bytes: 64 << 20,
        write_timeout: Some(Duration::from_secs(20)),
        read_timeout: None,
    }
}

/// Codigos de salida cuando el proceso no termina porque lo pida el navegador (`Shutdown`, 0): el
/// navegador los ve en `GoneReason::Crashed` y dicen que paso con el canal. Los de un mensaje que no
/// se puede leer son los de `ToRenderer::unreadable_exit`, que ademas dicen de que clase era.
const SALIDA_CANAL: i32 = 20;
const SALIDA_SIN_COMPOSITOR: i32 = 31;

/// El codigo de salida por un error del canal: 20 + el tipo (cerrado por el otro extremo, cortado,
/// roto por un envio que fallo antes, plazo agotado...).
fn salida_por(e: &sillar_sys::ipc::IpcError) -> i32 {
    use sillar_sys::ipc::IpcError as E;
    SALIDA_CANAL
        + match e {
            E::Disconnected => 0,
            E::Truncated => 1,
            E::Broken => 2,
            E::TimedOut => 3,
            E::TooLarge { .. } => 4,
            E::Closed => 5,
            E::QueueFull => 6,
            E::Io(_) => 7,
            E::Unresponsive => 8,
        }
}

/// Punto de entrada del proceso hijo. Comprueba el aislamiento antes de leer nada.
///
/// Codigos de salida: 0, cerrado por el navegador; 2, sin aislamiento; 3, sin canal; 4, no se
/// pudo saludar; 5, sin hilos; 6, sin `Init`; 7, sin numeros aleatorios del sistema; 20 a 28, el
/// canal se corto (ver `salida_por`); 31, sin compositor;
/// [`sillar_protocol::EXIT_UNREADABLE`] mas su clase, llego un mensaje que no se puede leer.
pub fn child_main(factory: EngineFactory) -> ! {
    // Como `main_entry`, para quien entre por aqui sin pasar por el (los binarios de prueba): el
    // modo de error heredado es global en el padre, y otro hilo suyo puede cambiarlo mientras crea
    // este proceso, que entonces no pasaria la comprobacion.
    sandbox::quiet_errors();
    if sandbox::verify_current().is_err() {
        std::process::exit(2);
    }
    let chan = match sandbox::child_channel(channel_limits()) {
        Ok(c) => Arc::new(c),
        Err(_) => std::process::exit(3),
    };
    // Como en release (`panic = "abort"`), tambien en las pruebas: un panico en cualquier hilo
    // termina el proceso como un fallo. Si no, el hilo moriria solo y el renderer saldria limpio.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        std::process::abort()
    }));
    // La pagina corre en un hilo con pila amplia, para la recursion de los scripts: Windows solo
    // gasta memoria en la que se llega a usar.
    let page = std::thread::Builder::new().name("sillar-page".into()).stack_size(PAGE_STACK_BYTES).spawn(move || {
        sillar_engine::set_thread_stack_budget(PAGE_SCRIPT_STACK_BYTES);
        run(chan, factory)
    });
    let code = page.ok().and_then(|p| p.join().ok()).unwrap_or(5);
    std::process::exit(code)
}

/// Pila reservada para el hilo de la pagina.
const PAGE_STACK_BYTES: usize = 64 << 20;
/// La que pueden gastar las recursiones de los scripts que pasan por codigo nativo: miles de niveles
/// (en release, 2 a 5 KiB cada uno); el resto queda para maquetar y compilar al fondo.
const PAGE_SCRIPT_STACK_BYTES: usize = 24 << 20;

/// Hilo lector del canal con el navegador: las respuestas de fuentes y de WebGL se entregan sin
/// pasar por el hilo principal (que puede estar esperandolas); el resto va al compositor o al hilo
/// principal. Al cortarse el canal, las esperas de WebGL acaban y el proceso se cierra; `salida` queda
/// entonces con el codigo que dice por que. Si llega algo que no se puede leer, devuelve el codigo
/// con el que salir ya.
fn read_browser(chan: &Channel, waiting: &wasm_memory::Waiting, comp: &mpsc::Sender<Msg>, tx: &wait::Sender<Wake>, salida: &AtomicI32) -> Option<u32> {
    let motivo = loop {
        let b = match chan.recv() {
            Ok(b) => b,
            Err(IpcError::TooLarge { .. }) => return Some(ToRenderer::unreadable_exit(&[])),
            Err(e) => break salida_por(&e),
        };
        // Lo de una peticion que un hilo espera bloqueado es suyo; lo demas sigue como siempre.
        let decoded = match ToRenderer::decode(&b).map(files::deliver_fetch) {
            Ok(None) => continue,
            Ok(Some(m)) => Ok(m),
            Err(e) => Err(e),
        };
        match decoded {
            Ok(ToRenderer::FontData { file, shared, frozen }) => waiting.fonts.deliver(file, shared, frozen),
            Ok(ToRenderer::WasmMemoryReply { id, granted }) => waiting.memory.deliver(id, granted),
            Ok(ToRenderer::ZoneRulesReply { request, changes }) => zones::deliver(request, changes),
            Ok(ToRenderer::Gl { ctx, data }) => webgl::deliver(ctx, data.0),
            // Un hilo la esta esperando.
            Ok(ToRenderer::FileData { request, data, .. }) if files::waited(request) => files::deliver(request, data.map(|d| d.0)),
            Ok(ToRenderer::FsAnswer { request, answer, .. }) if files::waited(request) => files::deliver_fs(request, answer),
            // Se cuenta aqui, sin esperar al motor: el script que esta corriendo ya lo ve. Al motor llega
            // despues, para quien lo escuche.
            Ok(m @ ToRenderer::CookiesChanged {}) => {
                crate::jar::changed();
                if tx.send(Wake::Message(m)).is_err() {
                    break SALIDA_SIN_COMPOSITOR;
                }
            }
            // Se apunta aqui, antes de entregar la respuesta que el script espere.
            Ok(ToRenderer::FrameRemoved { page }) => removed::mark(page),
            // Se apunta aqui: el hilo principal puede estar dentro del script que hay que cortar.
            Ok(m @ ToRenderer::Abandon { page, after_ms }) => {
                waiting.abandoned.abandon(page, after_ms);
                if tx.send(Wake::Message(m)).is_err() {
                    break 0;
                }
            }
            // El hilo principal esta esperandola.
            Ok(m @ (ToRenderer::DialogReply { .. } | ToRenderer::CookieReply { .. })) => dialogs::on_message(&m),
            Ok(m) => {
                input_arrived(&m);
                dialogs::on_message(&m);
                webgl::page_message(&m);
                files::page_message(&m);
                let m = match incoming(formats::gate(), m) {
                    Incoming::Compositor(m) => {
                        let _ = comp.send(Msg::Browser(m));
                        continue;
                    }
                    Incoming::Both(m) => {
                        if comp.send(Msg::Browser(m.clone())).is_err() {
                            break SALIDA_SIN_COMPOSITOR;
                        }
                        m
                    }
                    Incoming::Engine(m) => m,
                };
                if tx.send(Wake::Message(m)).is_err() {
                    break 0;
                }
            }
            // El navegador nunca envia mensajes invalidos: el canal no es fiable. No es un cierre
            // normal, y el codigo de salida lo dice.
            Err(_) => return Some(ToRenderer::unreadable_exit(&b)),
        }
    };
    salida.store(motivo, Ordering::Release);
    webgl::disconnected();
    waiting.memory.close();
    dialogs::disconnected();
    zones::disconnected();
    files::disconnected();
    let _ = tx.send(Wake::Message(ToRenderer::Shutdown {}));
    None
}

fn run(chan: Arc<Channel>, factory: EngineFactory) -> i32 {
    crate::identity::apply_in_renderer();
    // Tope de memoria lineal de WebAssembly de todo el proceso: min(4 GiB, 1/4 de la RAM fisica).
    if let Ok(m) = sillar_sys::system::memory_status() {
        sillar_webapi::set_wasm_memory_cap(m.total_physical / 4);
    }
    // `navigator.deviceMemory`: la memoria real, que las paginas solo ven redondeada.
    sillar_webapi::set_physical_memory_mb(sillar_sys::system::memory_status().map_or(0, |m| m.total_physical >> 20));
    // Sal del ruido de `navigator.connection`, una por proceso (como Chrome).
    let Ok(salt) = sillar_crypto::fachada::random_u64() else {
        return 7;
    };
    sillar_webapi::netinfo::set_salt(salt as u8);
    if chan.send(&ToBrowser::Hello { version: PROTOCOL_VERSION }.encode()).is_err() {
        return 4;
    }
    // La compilacion por adelantado, que nadie espera, no le quita tiempo al principal. Los scripts
    // que alguien espera se compilan a prioridad normal (ver `set_compile_thread_init`).
    sillar_engine::set_compile_thread_init(Box::new(|| {
        let _ = sillar_sys::process::lower_current_thread();
    }));
    let replies = Arc::new(fonts::FontReplies::default());
    let memory = Arc::default();
    wasm_memory::install(chan.clone(), Arc::clone(&memory));
    let (tx, rx) = wait::channel::<Wake>();
    // Aviso de los hilos del motor: como mucho uno en cola.
    let woken = Arc::new(AtomicBool::new(false));
    let waker: Arc<dyn Fn() + Send + Sync> = {
        let (tx, woken) = (tx.clone(), woken.clone());
        Arc::new(move || {
            if !woken.swap(true, Ordering::AcqRel) {
                let _ = tx.send(Wake::Engine);
            }
        })
    };
    let Ok((comp, positions)) = compositor::spawn(chan.clone(), tx.clone()) else { return 5 };
    webgl::install(chan.clone());
    formats::install(chan.clone());
    dialogs::install(chan.clone());
    sillar_webapi::set_zone_rules(zones::rules);
    files::install(chan.clone());
    let rcomp = comp.clone();
    let rchan = chan.clone();
    let abandoned = Arc::new(abandon::Abandoned::default());
    abandoned.govern_this_thread();
    let waiting = wasm_memory::Waiting { fonts: replies.clone(), memory, abandoned: abandoned.clone() };
    // Por que se acaba el proceso si no lo pidio el navegador: el codigo de salida lo dice (ver `salida_por`).
    let salida = Arc::new(AtomicI32::new(0));
    let rsal = salida.clone();
    let reader = std::thread::Builder::new().name("sillar-renderer-ipc".into()).spawn(move || {
        // Desde aqui mismo: el hilo principal puede estar ocupado, y con su salida normal
        // pareceria un cierre pedido.
        if let Some(code) = read_browser(&rchan, &waiting, &rcomp, &tx, &rsal) {
            std::process::exit(code as i32);
        }
    });
    if reader.is_err() {
        return 5;
    }
    let (index, files, scheme) = match rx.recv_timeout(INIT_TIMEOUT, false) {
        Ok(Wake::Message(ToRenderer::Init { version, font_index, font_files, scheme, .. })) if version == PROTOCOL_VERSION => (font_index, font_files, scheme),
        _ => return 6,
    };
    let faces = sillar_text::db::decode_index(&index.0).unwrap_or_default();
    let source = Arc::new(fonts::IpcFontSource::new(files, chan.clone(), replies));
    let fonts = Arc::new(FontDb::new(faces, source, FONT_BUDGET));
    let mut p = Process {
        chan,
        comp,
        positions,
        fonts,
        pages: HashMap::new(),
        factory,
        scheme,
        waker,
        environment: Arc::default(),
        // En Linux, hasta que el navegador diga que hay, lo propio: no lo que el motor supone de Windows.
        formats: if cfg!(target_os = "linux") { sillar_media::mime::OWN_FORMATS.map(String::from).to_vec() } else { Vec::new() },
        agents: Vec::new(),
        outbox: Outbox::default(),
        gc_pace: Default::default(),
        captures: Default::default(),
        abandoned,
    };
    // Lo recibido y aun sin atender: la entrada del usuario se adelanta al resto (ver `next`).
    let mut backlog: VecDeque<Wake> = VecDeque::new();
    loop {
        if backlog.is_empty() {
            match rx.try_recv() {
                Ok(m) => backlog.push_back(m),
                Err(_) => p.collect_when_idle(),
            }
        }
        if backlog.is_empty() {
            sillar_webapi::pending_input::clear();
            let timeout = p.next_deadline().map_or(Duration::from_secs(5), |d| d.saturating_duration_since(Instant::now()));
            // Con un temporizador a punto de vencer, la espera se afina.
            match rx.recv_timeout(timeout, p.timer_soon()) {
                Ok(m) => backlog.push_back(m),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        // Procesa lo que ya este en cola antes de pintar.
        // Sin pasarse: con mucho por llegar, la pantalla no puede esperar a todo.
        let began = Instant::now();
        let mut n = 0;
        while let Some(m) = {
            while let Ok(m) = rx.try_recv() {
                backlog.push_back(m);
            }
            next(&mut backlog)
        } {
            input_handled(&m);
            if !p.wake(m, &woken) {
                return salida.load(Ordering::Acquire);
            }
            n += 1;
            if drain_done(n, began.elapsed(), || backlog.iter().take(PRIORITY_SCAN).any(is_input)) {
                break;
            }
        }
        p.tick_and_paint();
    }
    0
}

/// Si, con `n` mensajes atendidos en `spent`, toca ya pintar y ejecutar tareas. La entrada que
/// siga esperando no se deja para despues del fotograma (es barata), pero con un limite: si no
/// deja de llegar, ni el fotograma ni las tareas pueden esperar para siempre.
fn drain_done(n: usize, spent: Duration, input_waiting: impl FnOnce() -> bool) -> bool {
    (n > 256 || spent > DRAIN_BUDGET) && (spent > INPUT_STARVATION || !input_waiting())
}

/// Siguiente mensaje que atender. Como las tareas de entrada de Chrome, la entrada del usuario
/// pasa por delante de la red y de los avisos de los hilos del motor: con una pagina que carga
/// muchos scripts, un clic no espera a que se ejecuten todos los que ya llegaron. No adelanta a
/// lo que cambia a que se refiere (otro documento, otro tamano, otra pagina), ni a otra entrada.
/// Las ordenes de edicion (Copiar, Pegar...) son entrada: llegan detras de la tecla que las pide y
/// no se cruzan con las siguientes. Pegar una imagen espera antes a sus trozos.
fn next(backlog: &mut VecDeque<Wake>) -> Option<Wake> {
    use ToRenderer as T;
    // El `Ping` que va detras de una entrada la confirma: se contesta en cuanto ella se atendio,
    // sin esperar a la red que tuviera delante.
    let input = |w: &Wake| is_input(w) || matches!(w, Wake::Message(T::Ping { .. }));
    let barrier = |w: &Wake| {
        matches!(
            w,
            Wake::Message(
                T::LoadDocument { .. }
                    | T::Resize { .. }
                    | T::Visibility { .. }
                    | T::CreatePage { .. }
                    | T::ClosePage { .. }
                    | T::Zoom { .. }
                    | T::Shutdown {}
                    | T::RestoreSameDocument { .. }
                    | T::ClipboardPixels { .. }
                    // La entrada no lo adelanta: quien recibe una tecla sabe ya que tiene el foco.
                    | T::FrameFocus { .. }
                    // Solo del modo de prueba: lo que ejecuta vale para la entrada que venga detras.
                    | T::TestEval { .. }
            )
        )
    };
    let at = backlog.iter().take(PRIORITY_SCAN).position(|w| input(w) || barrier(w)).filter(|i| input(&backlog[*i]));
    match at {
        Some(i) => backlog.remove(i),
        None => backlog.pop_front(),
    }
}

/// Si `e` cuenta para `isInputPending` y si es continua.
fn continuous(e: &InputEvent) -> Option<bool> {
    use InputEvent as E;
    match e {
        E::MouseMove { .. } | E::MouseMotion { .. } | E::Wheel { .. } => Some(true),
        E::MouseDown { .. }
        | E::MouseUp { .. }
        | E::Key { .. }
        | E::Text { .. }
        | E::ImeStart {}
        | E::ImePreedit { .. }
        | E::ImeCommit { .. }
        | E::ImeEnd {}
        | E::ImeDelete { .. } => Some(false),
        _ => None,
    }
}

/// La entrada `m` recien leida del navegador queda pendiente hasta que la atiende el hilo principal.
fn input_arrived(m: &ToRenderer) {
    if let ToRenderer::Input { page, doc, event } = m
        && let Some(c) = continuous(event)
    {
        sillar_webapi::pending_input::arrived(*page, *doc, c);
    }
}

fn input_handled(w: &Wake) {
    let (page, event) = match w {
        Wake::Message(ToRenderer::Input { page, event, .. }) | Wake::Wheel(page, event) => (*page, event),
        _ => return,
    };
    if let Some(c) = continuous(event) {
        sillar_webapi::pending_input::handled(page, c);
    }
}

fn is_input(w: &Wake) -> bool {
    let user = |m: &ToRenderer| matches!(m, ToRenderer::Input { .. } | ToRenderer::Edit { .. } | ToRenderer::MediaMenu { .. } | ToRenderer::TabEnter { .. });
    matches!(w, Wake::Message(m) if user(m)) || matches!(w, Wake::Wheel(..) | Wake::Scrolled(_))
}

/// Mensajes en espera que se miran para adelantar la entrada.
const PRIORITY_SCAN: usize = 4096;

/// Lo que despierta al hilo principal.
pub enum Wake {
    Message(ToRenderer),
    /// Un hilo del motor termino un trabajo.
    Engine,
    /// El compositor desplazo la pagina: la posicion esta en el buzon.
    Scrolled(PageId),
    /// La rueda ya atendida por el compositor.
    Wheel(PageId, InputEvent),
    /// Refresco del monitor que la pagina esperaba para su `requestAnimationFrame`.
    Tick(PageId),
    /// Lo ultimo que grabo la pagina ya esta en pantalla.
    Shown(PageId),
}

struct Page {
    engine: Box<dyn PageEngine>,
    ctx: PageCtx,
    visible: bool,
    /// Su pestana no se ve: con un marco sin mostrar no basta.
    background: bool,
    next_tick: Option<Instant>,
    /// Se pidio un aviso de refresco al compositor.
    asked: bool,
    /// Llego el aviso: toca un fotograma de animacion.
    frame: bool,
    /// Cuando se entrego al compositor algo que aun no mostro.
    in_flight: Option<Instant>,
    /// En la cache de ida y vuelta: ni tareas ni fotogramas.
    frozen: bool,
    /// El motor es el visor de PDF (ver [`pdf_view`]).
    pdf: bool,
    /// Ancho, alto, escala y zoom actuales, para crear otro motor para la pagina.
    geometry: (u32, u32, f32, f32),
    /// El agente del que es su documento (ver `agents`), y lo dicho del que va a cargar.
    group: Option<u64>,
    member: Option<agents::Membership>,
    claim: agents::Claim,
    /// Trozos de un mensaje de ventana o puerto que aun no llego entero.
    parts: Vec<u8>,
    /// Lo mismo para cada WebSocket (`WsPart`).
    ws_parts: HashMap<u32, Vec<u8>>,
    /// Sus documentos son de un marco.
    child: bool,
    /// La ficha de la transicion del documento que va a cargar; 0 ninguna.
    inbound: u64,
    /// El documento tras cuya carga ya se miro si recoger basura; 0 ninguno.
    collected: DocumentId,
    /// El documento de la ultima recogida en reposo y lo que ocupaba su heap despues.
    gc_live: (DocumentId, usize),
    /// Se acaba de ocultar: toca mirar si recoger.
    gc_on_hide: bool,
}

struct Process {
    chan: Arc<Channel>,
    comp: mpsc::Sender<Msg>,
    positions: Positions,
    fonts: Arc<FontDb>,
    pages: HashMap<PageId, Page>,
    factory: EngineFactory,
    scheme: ColorScheme,
    waker: Arc<dyn Fn() + Send + Sync>,
    environment: Arc<Environment>,
    /// Formatos de medios del sistema, cuando se conozcan.
    formats: Vec<String>,
    agents: Vec<agents::Group>,
    /// Lo que sale hacia otras ventanas.
    outbox: Outbox,
    /// Cuanto se prevee que tarde recoger.
    gc_pace: Pace,
    /// Capturas de transiciones entre documentos que esperan al que llega.
    captures: transition::Captures,
    /// Las paginas que el navegador deja atras, para cortar lo que corra en ellas.
    abandoned: Arc<abandon::Abandoned>,
}

impl Process {
    /// Devuelve `false` para terminar.
    fn wake(&mut self, w: Wake, woken: &AtomicBool) -> bool {
        match w {
            Wake::Message(m) => self.handle(m),
            Wake::Engine => {
                woken.store(false, Ordering::Release);
                let now = Instant::now();
                for p in self.pages.values_mut() {
                    p.next_tick = Some(now);
                }
                true
            }
            Wake::Scrolled(page) => {
                let at = self.positions.lock().ok().and_then(|mut p| p.remove(&page));
                if let Some((to, serial)) = at {
                    self.lend(page);
                    if let Some(p) = self.pages.get_mut(&page) {
                        p.engine.scrolled(&mut p.ctx, to, serial);
                        p.engine.settle(&mut p.ctx);
                        Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
                    }
                    self.give_back(page);
                }
                true
            }
            Wake::Wheel(page, event) => {
                self.lend(page);
                if let Some(p) = self.pages.get_mut(&page) {
                    p.engine.wheel_seen(&mut p.ctx, &event);
                    p.engine.settle(&mut p.ctx);
                    Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
                }
                self.give_back(page);
                true
            }
            Wake::Tick(page) => {
                if let Some(p) = self.pages.get_mut(&page) {
                    (p.asked, p.frame) = (false, true);
                }
                true
            }
            Wake::Shown(page) => {
                if let Some(p) = self.pages.get_mut(&page) {
                    p.in_flight = None;
                }
                true
            }
        }
    }

    fn send(&self, m: &ToBrowser) {
        let _ = self.chan.send(&m.encode());
    }

    fn flush(chan: &Channel, outbox: &mut Outbox, ctx: &mut PageCtx) {
        for m in ctx.out.drain(..) {
            outbox.push(m, &mut |m| {
                let _ = chan.send(&m.encode());
            });
        }
    }

    /// Un cambio de un area de `localStorage`, para los documentos `to` que sigan en su pagina. Una
    /// congelada pone al dia su copia sin recibir el evento.
    fn storage_changed(&mut self, to: &[(PageId, DocumentId)], change: &StorageChange) {
        if change.write != 0 {
            crate::area::settle(change.write);
        }
        for &(page, doc) in to {
            self.tell_page(page, |p| {
                let tell = change.event && doc != change.writer && !p.frozen;
                p.engine.storage_changed(&mut p.ctx, doc, change, tell);
                tell
            });
        }
    }

    /// Algo del navegador que no va dirigido a una pagina: `f` se lo da al motor de `page` y dice si
    /// dejo algo por hacer.
    fn tell_page(&mut self, page: PageId, f: impl FnOnce(&mut Page) -> bool) {
        self.lend(page);
        if let Some(p) = self.pages.get_mut(&page) {
            if f(p) {
                p.engine.settle(&mut p.ctx);
                p.next_tick = Some(Instant::now());
            }
            Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
        }
        self.give_back(page);
    }

    /// Devuelve `false` para terminar.
    fn handle(&mut self, m: ToRenderer) -> bool {
        use ToRenderer as T;
        let page_id = match &m {
            T::Shutdown {} => return false,
            T::Ping { seq } => {
                self.send(&ToBrowser::Pong { seq: *seq });
                return true;
            }
            T::Init { .. } | T::FontData { .. } | T::Gl { .. } | T::WasmMemoryReply { .. } | T::ZoneRulesReply { .. } => return true,
            T::CookiesChanged {} => {
                for page in self.pages.keys().copied().collect::<Vec<_>>() {
                    self.tell_page(page, |p| !p.frozen && p.engine.cookies_changed(&mut p.ctx));
                }
                return true;
            }
            T::StorageChanged { to, change } => {
                self.storage_changed(to, change);
                return true;
            }
            T::MessageCredit { bytes, messages } => {
                let chan = &self.chan;
                self.outbox.credit(*bytes, *messages, &mut |m| {
                    let _ = chan.send(&m.encode());
                });
                return true;
            }
            T::MessagePart { page, first, data } => {
                if let Some(p) = self.pages.get_mut(page) {
                    if *first {
                        p.parts.clear();
                    }
                    if p.parts.len() + data.0.len() <= limits::MAX_WINDOW_MESSAGE {
                        p.parts.extend_from_slice(&data.0);
                    }
                }
                return true;
            }
            T::Environment { reduced_motion, time_zone, zone, languages, pdf_viewer } => {
                self.environment = Arc::new(Environment {
                    reduced_motion: *reduced_motion,
                    time_zone: time_zone.clone(),
                    zone: zone.clone(),
                    languages: languages.clone(),
                    pdf_viewer: *pdf_viewer,
                });
                let environment = self.environment.clone();
                self.each_page(|p| p.engine.set_environment(&mut p.ctx, environment.clone()));
                return true;
            }
            T::SetColorScheme { scheme } => {
                self.scheme = *scheme;
                self.each_page(|p| p.engine.set_color_scheme(&mut p.ctx, *scheme));
                return true;
            }
            T::MediaFormats { formats } => {
                let ready = |f: &[String]| f.iter().any(|s| s == sillar_media::mime::GPU_READY);
                // El proceso de GPU acaba de arrancar: lo que quedo sin presentar sale ahora.
                let arrived = ready(formats) && !ready(&self.formats);
                self.formats = formats.clone();
                self.each_page(|p| {
                    p.engine.set_media_formats(formats);
                    if arrived {
                        p.engine.gpu_ready(&mut p.ctx);
                    }
                });
                return true;
            }
            T::CreatePage { page, width, height, scale, zoom, visible, background } => {
                let mut engine = (self.factory)(EngineInit {
                    page: *page,
                    fonts: self.fonts.clone(),
                    width: *width,
                    height: *height,
                    scale: *scale,
                    zoom: *zoom,
                    visible: *visible,
                    background: *background,
                    scheme: self.scheme,
                    waker: self.waker.clone(),
                    environment: self.environment.clone(),
                    wire: Some(self.chan.clone()),
                });
                if !self.formats.is_empty() {
                    engine.set_media_formats(&self.formats);
                }
                let ctx = PageCtx {
                    id: *page,
                    doc: 0,
                    fonts: self.fonts.clone(),
                    out: Vec::new(),
                    dirty: true,
                    raf: false,
                    next_id: 0,
                    frame_acks: Vec::new(),
                    pixels: Vec::new(),
                    uploads: HashMap::new(),
                    codecs: Default::default(),
                    navigated: false,
                    leaving: false,
                    loaded: 0,
                    title: String::new(),
                };
                let geometry = (*width, *height, *scale, *zoom);
                self.pages.insert(
                    *page,
                    Page {
                        engine,
                        ctx,
                        visible: *visible,
                        background: *background,
                        next_tick: None,
                        asked: false,
                        frame: false,
                        in_flight: None,
                        frozen: false,
                        pdf: false,
                        geometry,
                        group: None,
                        member: None,
                        claim: Default::default(),
                        parts: Vec::new(),
                        ws_parts: HashMap::new(),
                        child: false,
                        inbound: 0,
                        collected: 0,
                        gc_live: (0, 0),
                        gc_on_hide: false,
                    },
                );
                return true;
            }
            // Si llega a atenderse, no habia un script colgado: lo que venga corre con su tope.
            T::Abandon { .. } => {
                self.abandoned.rest();
                return true;
            }
            T::ClosePage { page } => {
                self.abandoned.forget(*page);
                // El documento se va (otra pagina, otro sitio, la pestana se cierra): sus oyentes
                // de salida corren con su plazo y solo sale lo que puede enviar un documento
                // retirado. Uno congelado ya recibio `pagehide`.
                removed::forget(*page);
                self.retire_from_agent(*page);
                sillar_webapi::pending_input::forget(*page);
                if let Some(mut p) = self.pages.remove(page) {
                    if !p.frozen {
                        p.engine.unload_document(&mut p.ctx);
                        Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
                    }
                    // Las memorias de video que aun mapeara.
                    let mut released = Vec::new();
                    p.ctx.codecs.clear(&mut released);
                    for m in released {
                        self.send(&m);
                    }
                }
                return true;
            }
            // Son del compositor.
            T::Surface { .. } | T::SurfaceAck { .. } | T::FrameTick { .. } => return true,
            T::UploadCredit { page, request, bytes } => {
                if let Some(p) = self.pages.get_mut(page) {
                    p.ctx.upload_credit(*request, *bytes);
                    Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
                }
                return true;
            }
            T::LoadDocument { page, .. }
            | T::DocumentData { page, .. }
            | T::DocumentEnd { page, .. }
            | T::DocumentTiming { page, .. }
            | T::NetResponse { page, .. }
            | T::NetData { page, .. }
            | T::NetEnd { page, .. }
            | T::NetBlocked { page, .. }
            | T::UploadSent { page, .. }
            | T::Input { page, .. }
            | T::Resize { page, .. }
            | T::Screen { page, .. }
            | T::Visibility { page, .. }
            | T::GlLayers { page, .. }
            | T::Find { page, .. }
            | T::StopFind { page, .. }
            | T::Print { page, .. }
            | T::Zoom { page, .. }
            | T::Stop { page }
            | T::Edit { page, .. }
            | T::MediaMenu { page, .. }
            | T::MediaButton { page, .. }
            | T::ClipboardPixels { page, .. }
            | T::ClipboardReply { page, .. }
            | T::DialogReply { page, .. }
            | T::FileChosen { page, .. }
            | T::FileData { page, .. }
            | T::FsAnswer { page, .. }
            | T::PermissionReply { page, .. }
            | T::CookieReply { page, .. }
            | T::StorageReply { page, .. }
            | T::MediaEvent { page, .. }
            | T::ScriptContext { page, .. }
            | T::AdoptPopup { page, .. }
            | T::RestoreSameDocument { page, .. }
            | T::HistoryList { page, .. }
            | T::TraversalLeaving { page, .. }
            | T::Freeze { page }
            | T::Thaw { page, .. }
            | T::Swap { page, .. }
            | T::TransitionInbound { page, .. }
            | T::Reveal { page, .. }
            | T::BeforeUnload { page, .. }
            | T::FrameContext { page, .. }
            | T::FrameLoaded { page, .. }
            | T::FrameKept { page, .. }
            | T::FrameMessage { page, .. }
            | T::WindowState { page, .. }
            | T::FrameTree { page, .. }
            | T::PortMessage { page, .. }
            | T::Idb { page, .. }
            | T::Cache { page, .. }
            | T::ServiceWorker { page, .. }
            | T::StartServiceWorker { page, .. }
            | T::StartSharedWorker { page, .. }
            | T::SharedWorkerConnect { page, .. }
            | T::PortsArrive { page, .. }
            | T::SharedWorkerError { page, .. }
            | T::Broadcast { page, .. }
            | T::Locks { page, .. }
            | T::Credentials { page, .. }
            | T::PermissionStates { page, .. }
            | T::Capture { page, .. }
            | T::Device { page, .. }
            | T::Codec { page, .. }
            | T::Drag { page, .. }
            | T::FrameRendered { page, .. }
            | T::FrameWatch { page, .. }
            | T::Sight { page, .. }
            | T::FrameFocus { page, .. }
            | T::TabEnter { page, .. }
            | T::Fullscreen { page, .. }
            | T::PointerLock { page, .. }
            | T::PictureInPicture { page, .. }
            | T::FrameFullscreen { page, .. }
            | T::WsOpened { page, .. }
            | T::WsMessage { page, .. }
            | T::WsPart { page, .. }
            | T::WsSent { page, .. }
            | T::WsFailed { page, .. }
            | T::WsClosed { page, .. }
            | T::AutofillFill { page, .. }
            // La apunta el hilo que lee (ver `removed`): aqui no llega.
            | T::FrameRemoved { page }
            | T::TestEval { page, .. } => *page,
        };
        // El documento que se va deja su agente antes de que el nuevo entre en el suyo.
        if let T::LoadDocument { doc, response, .. } = &m {
            self.abandoned.forget(page_id);
            self.retire_from_agent(page_id);
            if !pdf_view::is_pdf(&response.content_type) {
                self.join_agent(page_id, *doc, &response.url);
            }
        }
        // Una pagina congelada sale de su agente (no se le presta nada) y vuelve al revivir. La que
        // queda sola en el se queda: el runtime que se congela es el del agente.
        let freezing = matches!(m, T::Freeze { .. });
        if matches!(m, T::Thaw { .. }) {
            self.abandoned.forget(page_id);
            self.enter_agent(page_id);
        }
        self.lend(page_id);
        // Al cargar otro documento el que sale puede ser de otro origen: no ve ninguna.
        if matches!(m, T::LoadDocument { .. }) {
            sillar_webapi::pending_input::leave();
        }
        self.handle_page(page_id, m);
        self.give_back(page_id);
        self.report_left_behind();
        if freezing && self.pages.get(&page_id).is_some_and(|p| p.frozen) {
            self.abandoned.forget(page_id);
            if !self.alone_in_agent(page_id) {
                self.leave_agent(page_id);
            }
        }
        true
    }

    fn each_page(&mut self, mut f: impl FnMut(&mut Page)) {
        let pages: Vec<PageId> = self.pages.keys().copied().collect();
        for id in pages {
            self.lend(id);
            if let Some(p) = self.pages.get_mut(&id) {
                f(p);
                p.engine.settle(&mut p.ctx);
                Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
            }
            self.give_back(id);
        }
    }

    /// Atiende el mensaje `m` de la pagina `page_id`.
    fn handle_page(&mut self, page_id: PageId, m: ToRenderer) {
        use ToRenderer as T;
        let Some(p) = self.pages.get_mut(&page_id) else {
            // La manija de memoria de una pagina ya cerrada no se queda aqui.
            if let T::Codec { doc, decoder, event, .. } = m
                && let Some(release) = crate::codecs::discard((page_id, doc), decoder, event)
            {
                self.send(&release);
            }
            return;
        };
        // Un PDF lo muestra el visor y lo demas el motor de paginas: si cambia, cambia el motor.
        if let T::LoadDocument { response, .. } = &m
            && pdf_view::is_pdf(&response.content_type) != p.pdf
        {
            p.engine.unload_document(&mut p.ctx);
            p.pdf = !p.pdf;
            let (width, height, scale, zoom) = p.geometry;
            let init = EngineInit {
                page: page_id,
                fonts: self.fonts.clone(),
                width,
                height,
                scale,
                zoom,
                visible: p.visible,
                background: p.background,
                scheme: self.scheme,
                waker: self.waker.clone(),
                environment: self.environment.clone(),
                wire: Some(self.chan.clone()),
            };
            p.engine = if p.pdf { pdf_view::create(init) } else { (self.factory)(init) };
            if !self.formats.is_empty() {
                p.engine.set_media_formats(&self.formats);
            }
        }
        let (e, h) = (&mut p.engine, &mut p.ctx);
        match m {
            T::LoadDocument { doc, response, secure_context, .. } => {
                p.parts = Vec::new();
                p.ws_parts = HashMap::new();
                h.uploads.clear();
                h.codecs.clear(&mut h.out);
                start_document(e.as_mut(), h, doc, &response, secure_context, |h| Self::flush(&self.chan, &mut self.outbox, h));
                if let Some(captured) = self.captures.take(std::mem::take(&mut p.inbound), Instant::now()) {
                    e.set_inbound_transition(captured);
                }
            }
            T::DocumentData { doc, data, .. } if doc == h.doc => e.document_data(h, &data.0),
            T::DocumentEnd { doc, error, .. } if doc == h.doc => e.document_end(h, error),
            T::DocumentTiming { doc, body, .. } if doc == h.doc => e.document_timing(h, &body),
            T::NetResponse { request, head, timing, .. } => {
                e.resource_timing(h, request, Some(&timing), None);
                e.fetch_response(h, request, &head)
            }
            T::NetData { request, data, .. } => e.fetch_data(h, request, &data.0),
            T::NetEnd { request, error, body, .. } => {
                h.uploads.remove(&request);
                e.resource_timing(h, request, None, body.as_ref());
                e.fetch_end(h, request, error)
            }
            T::NetBlocked { request, blocked, requested, .. } => e.fetch_blocked(h, request, &blocked, &requested),
            T::UploadSent { doc, request, sent, .. } if doc == h.doc => e.upload_sent(h, request, sent),
            T::Input { doc, event, .. } if doc == h.doc || !event.acts_on_document() => {
                let done = crate::tab_walk::input(e.as_mut(), h, doc, &event);
                h.out.extend(done)
            }
            // De un documento que ya no esta: no hay quien la anule, y no se hace esperar.
            T::Input { event: InputEvent::Key { ask: ask @ 1.., .. }, .. } => h.out.push(ToBrowser::KeyAnswer { page: h.id, ask, prevented: false }),
            T::TabEnter { doc, entry, .. } if doc == h.doc => {
                let done = crate::tab_walk::enter(e.as_mut(), h, doc, entry);
                h.out.extend(done)
            }
            T::Resize { width, height, scale, .. } => {
                (p.geometry.0, p.geometry.1, p.geometry.2) = (width, height, scale);
                e.resize(h, width, height, scale);
                h.dirty = true;
            }
            T::Screen { screen, avail, window, view, .. } => {
                let r = |r: Rect| sillar_webapi::Rect { x: f64::from(r.x), y: f64::from(r.y), width: f64::from(r.width), height: f64::from(r.height) };
                e.set_screen(h, sillar_webapi::ScreenInfo { screen: r(screen), avail: r(avail), window: r(window), view: r(view), zoom: 0.0 });
                h.dirty = true;
            }
            T::Visibility { visible, background, .. } => {
                h.leaving |= !visible;
                // La basura se recoge al dejar de mostrarse, no en un marco que nunca se vio.
                p.gc_on_hide = !visible && (p.visible || p.gc_on_hide);
                (p.visible, p.background) = (visible, background);
                e.set_visibility(h, visible, background);
                h.dirty = true;
            }
            T::GlLayers { on, .. } => e.set_gl_layers(h, on),
            T::Find { find_id, text, forward, match_case, find_next, .. } => e.find(h, find_id, &text, forward, match_case, find_next),
            T::StopFind { action, .. } => e.stop_find(h, action),
            T::Print { doc, backgrounds, .. } => {
                let pages = if doc == h.doc { e.print(h, backgrounds) } else { None };
                print::send(h.id, pages, &h.title);
                h.dirty = true;
            }
            T::Zoom { factor, .. } => {
                p.geometry.3 = factor;
                e.set_zoom(h, factor);
            }
            T::Stop { .. } => e.stop(h),
            T::TestEval { code, .. } => e.test_eval(h, &code),
            T::Edit { command, command_id, data, .. } => {
                let data = clipboard::receive(&mut h.pixels, data);
                e.edit(h, command, command_id, Some(&data))
            }
            T::ClipboardPixels { data, .. } => clipboard::chunk(&mut h.pixels, &data.0),
            T::ClipboardReply { doc, request, status, data, .. } => {
                let data = clipboard::receive(&mut h.pixels, data);
                if doc == h.doc {
                    e.clipboard_reply(h, request, clipboard::outcome(status, data));
                }
            }
            // La entrega el hilo lector a quien la espera (ver `dialogs`).
            T::DialogReply { .. } => {}
            T::FileChosen { doc, request, files, more, .. } if doc == h.doc => e.files_chosen(h, request, files, more),
            T::FsAnswer { doc, request, answer, .. } if doc == h.doc => e.fs_answer(h, request, answer),
            T::FileData { doc, request, data, .. } if doc == h.doc => e.file_data(h, request, data.map(|d| d.0)),
            T::PermissionReply { request, granted, .. } => e.permission_reply(h, request, granted),
            T::PermissionStates { permissions, .. } => e.permission_states(h, permissions),
            T::StorageReply { request, result, .. } => e.storage_reply(h, request, &result),
            T::MediaEvent { doc, player, event, .. } => media_event(e.as_mut(), h, doc, player, event),
            T::WsOpened { doc, socket, protocol, extensions, .. } if doc == h.doc => e.ws_notice(h, socket, WsNotice::Opened { protocol, extensions }),
            T::WsPart { doc, socket, data, .. } if doc == h.doc => {
                let buf = p.ws_parts.entry(socket).or_default();
                if buf.len() + data.0.len() <= limits::MAX_WS_MESSAGE {
                    buf.extend_from_slice(&data.0);
                }
            }
            T::WsMessage { doc, socket, binary, mut data, .. } if doc == h.doc => {
                if let Some(mut whole) = p.ws_parts.remove(&socket) {
                    whole.extend_from_slice(&data.0);
                    data.0 = whole;
                }
                let n = if binary { WsNotice::Binary(data.0) } else { WsNotice::Text(String::from_utf8_lossy(&data.0).into_owned()) };
                e.ws_notice(h, socket, n)
            }
            T::WsSent { doc, socket, bytes, .. } if doc == h.doc => e.ws_notice(h, socket, WsNotice::Sent(bytes as usize)),
            T::WsFailed { doc, socket, .. } if doc == h.doc => e.ws_notice(h, socket, WsNotice::Error),
            T::WsClosed { doc, socket, code, reason, clean, .. } if doc == h.doc => {
                p.ws_parts.remove(&socket);
                e.ws_notice(h, socket, WsNotice::Closed { code, reason, clean })
            }
            T::RestoreSameDocument { doc, url, index, history, user, cancelable, .. } if doc == h.doc => {
                e.restore_same_document(h, &url, index, *history, user, cancelable)
            }
            T::HistoryList { doc, history, .. } if doc == h.doc => e.history_listed(h, *history),
            T::TraversalLeaving { doc, key, .. } if doc == h.doc => {
                h.leaving = true;
                e.traversal_leaving(h, &key);
            }
            T::BeforeUnload { page, request } => {
                let wants = !p.frozen && e.before_unload(h);
                // Lo que pidieron sus oyentes sale antes que la respuesta, y lo escrito en sus
                // formularios: quien va a dejarlo aun esta a tiempo de guardarlo.
                e.settle(h);
                if !p.frozen {
                    e.report_forms(h);
                }
                h.out.push(ToBrowser::BeforeUnloadReply { page, doc: h.doc, request, wants });
            }
            T::Swap { kind, to, transition, .. } => {
                let to = to.map(|to| crate::history::entry(*to));
                if transition == 0 || p.frozen {
                    e.swap(kind, to);
                } else if let Some(captured) = e.swap_with_transition(h, kind, to) {
                    self.captures.put(transition, captured, Instant::now());
                }
            }
            T::TransitionInbound { transition, .. } => p.inbound = transition,
            T::Reveal { entry, from, transition, .. } => {
                e.reveal(crate::history::entry(*entry), from.map(|f| crate::history::entry(*f)));
                if let Some(captured) = self.captures.take(transition, Instant::now()) {
                    e.set_inbound_transition(captured);
                }
            }
            T::Freeze { page } => {
                // Con un script cortado el documento quedo a medias: no se guarda para volver a el.
                let ok = !self.abandoned.was_cut(page) && e.freeze(h);
                p.frozen = ok;
                h.out.push(ToBrowser::Frozen { page, doc: h.doc, ok });
            }
            T::Thaw { session, .. } => {
                p.frozen = false;
                if let Some(items) = session {
                    e.session_storage_changed(items);
                }
                e.thaw(h);
                h.dirty = true;
                p.next_tick = Some(Instant::now());
            }
            T::FrameContext { doc, tab, depth, ancestors, origin, base, name, cookies_blocked, look, parent, key, frame, .. } => {
                let link = Some(sillar_engine::host::FrameLink { parent, key, frame });
                p.claim.origin = Some((doc, origin.clone()));
                p.child = true;
                e.frame_context(h, engine::FrameContext { doc, tab, depth, ancestors, origin, base, name, cookies_blocked, look, link })
            }
            T::Fullscreen { doc, request, on, .. } if doc == h.doc => e.fullscreen_reply(h, request, on),
            T::PointerLock { doc, request, result, .. } if doc == h.doc => e.pointer_lock_reply(h, request, result as u8),
            T::MediaMenu { action, .. } => e.media_menu(h, action),
            T::MediaButton { button, position_ms, .. } => e.media_button(h, button, position_ms),
            T::PictureInPicture { doc, player, event, width, height, .. } if doc == h.doc => e.picture_in_picture(h, player, event, width, height),
            T::FrameFullscreen { doc, frame, on, .. } if doc == h.doc => {
                e.frame_fullscreen(h, frame, on);
                if on && h.frame_acks.len() < limits::MAX_FRAMES_PER_DOCUMENT {
                    h.frame_acks.push(frame);
                    h.dirty = true;
                }
            }
            T::FrameLoaded { doc, frame, .. } if doc == h.doc => e.frame_loaded(h, frame),
            T::FrameKept { doc, frame, .. } if doc == h.doc => e.frame_kept(h, frame),
            T::FrameMessage { doc, source, origin, data, ports, .. } if doc == h.doc => {
                let data = joined(&mut p.parts, data);
                e.frame_message(h, source, &origin, &data.0, &ports)
            }
            m @ T::FrameTree { doc, .. } if doc == h.doc => {
                if let Some(tree) = crate::translate::frame_tree(m) {
                    e.frame_tree(h, tree)
                }
            }
            T::PortMessage { doc, port, data, ports, .. } if doc == h.doc => {
                let data = joined(&mut p.parts, data);
                e.port_message(h, port, &data.0, &ports)
            }
            T::WindowState { doc, state, .. } => e.window_state(h, doc, state),
            T::Idb { doc, ctx, data, .. } if doc == h.doc => e.idb_message(h, ctx, &data.0),
            T::Cache { doc, ctx, data, .. } if doc == h.doc => e.cache_message(h, ctx, &data.0),
            T::ServiceWorker { doc, ctx, data, .. } if doc == h.doc => e.sw_message(h, ctx, &data.0),
            T::StartServiceWorker { doc, url, module, start, .. } if doc == h.doc => e.start_service_worker(h, &url, module, &start.0),
            T::StartSharedWorker { doc, url, name, module, credentials, source, .. } if doc == h.doc => {
                let source = source.map(|data| joined(&mut p.parts, data).0);
                let credentials = match credentials {
                    Credentials::Omit => "omit",
                    Credentials::Include => "include",
                    Credentials::SameOrigin => "same-origin",
                };
                e.start_shared_worker(h, &url, &name, module, credentials, source)
            }
            T::SharedWorkerConnect { doc, port, peer, .. } if doc == h.doc => e.shared_worker_connect(h, port, peer),
            T::PortsArrive { doc, ctx, ports, .. } if doc == h.doc => e.sw_ports_arrive(h, ctx, &ports),
            T::SharedWorkerError { doc, id, message, .. } if doc == h.doc => e.shared_worker_error(h, id, &message),
            T::Broadcast { doc, ctx, channels, data, .. } if doc == h.doc => {
                let data = joined(&mut p.parts, data);
                e.coord_event(h, ctx, sillar_webapi::CoordEvent::Message { channels, data: data.0 });
            }
            T::Locks { doc, ctx, event, .. } if doc == h.doc => e.coord_event(h, ctx, crate::translate::lock_event(event)),
            T::Credentials { doc, event, .. } if doc == h.doc => e.credentials_event(h, passkeys::to_page(event)),
            T::Capture { doc, event, .. } if doc == h.doc => {
                let (event, answer) = crate::capture::to_page(event);
                if let Some(op) = answer {
                    h.capture(op);
                }
                e.capture_event(h, event)
            }
            T::Device { doc, event, .. } if doc == h.doc => e.device_event(h, devices::to_page(event)),
            T::Codec { doc, decoder, event, .. } => {
                if let Some(ev) = h.codecs.event((h.id, doc), doc == h.doc, decoder, event, &mut h.out) {
                    e.codec_event(h, decoder, ev);
                }
            }
            T::Drag { doc, tell, .. } if doc == h.doc => {
                if let Some(ask) = e.drag(h, tell) {
                    h.out.push(ToBrowser::Drag { page: h.id, doc, ask });
                }
            }
            T::FrameRendered { rendered, .. } => e.set_rendered(h, rendered),
            T::FrameWatch { doc, frame, watch, .. } if doc == h.doc => e.watch_frame(h, frame, watch),
            T::Sight { given, place, .. } => e.set_sight(h, given, place),
            // Puede adelantar a su documento: se guarda hasta que llegue (ver `set_frame_focus`).
            T::FrameFocus { doc, at, .. } => e.set_frame_focus(h, doc, &at),
            T::AutofillFill { doc, field, values, .. } if doc == h.doc => e.autofill(h, field, &values),
            T::AdoptPopup { doc, from, .. } => p.claim.adopt = Some((doc, from)),
            T::ScriptContext {
                doc,
                enabled,
                cookies_allowed,
                data_blocked,
                cookies,
                local,
                session,
                visited,
                referrer,
                history_length,
                history,
                time_origin_ms,
                navigation,
                navigation_kind,
                redirects,
                permissions,
                cross_origin_isolated,
                features,
                agent,
                sandbox,
                inherited_origin,
                inherited_base,
                ..
            } => {
                p.claim.script = Some((doc, agent, cross_origin_isolated));
                // La direccion de un `about:blank` no dice su origen.
                if !inherited_base.is_empty() {
                    p.claim.origin = Some((doc, inherited_origin.clone()));
                }
                let c = ScriptContext {
                    doc,
                    enabled,
                    cookies_allowed,
                    data_blocked,
                    cookies,
                    local,
                    session: session.kept.then_some(*session),
                    visited,
                    referrer,
                    history_length,
                    history: *history,
                    time_origin_ms,
                    navigation: *navigation,
                    navigation_kind,
                    redirects,
                    permissions,
                    cross_origin_isolated,
                    features,
                    sandbox,
                    inherited: (!inherited_base.is_empty()).then_some((inherited_origin, inherited_base)),
                };
                e.script_context(h, c);
            }
            _ => {}
        }
        p.engine.settle(&mut p.ctx);
        Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
    }

    /// Al irse o esconderse un documento, lo escrito en los demas de este proceso (sus marcos, o
    /// la pagina que lo contiene) se cuenta ya, como lo suyo: sin esperar a su plazo ni a nadie.
    fn report_left_behind(&mut self) {
        let left = self.pages.values_mut().fold(false, |any, p| std::mem::take(&mut p.ctx.leaving) | any);
        if !left {
            return;
        }
        let pages: Vec<PageId> = self.pages.iter().filter(|(_, p)| !p.frozen).map(|(id, _)| *id).collect();
        for id in pages {
            self.lend(id);
            if let Some(p) = self.pages.get_mut(&id) {
                p.engine.report_forms(&mut p.ctx);
                Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
            }
            self.give_back(id);
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        let each = |p: &Page| {
            let frame = (p.frame || (p.ctx.raf && !p.asked)).then(Instant::now);
            let commit = (p.ctx.dirty && p.visible).then(|| p.in_flight.map_or_else(Instant::now, |t| t + COMMIT_TIMEOUT));
            [p.next_tick, frame.filter(|_| p.visible), commit].into_iter().flatten().min()
        };
        self.pages.values().filter(|p| !p.frozen).filter_map(each).chain(self.captures.deadline()).min()
    }

    /// Con el hilo libre (nada en cola ni a punto de vencer), recoge lo que toque (ver `idle_gc`).
    fn collect_when_idle(&mut self) {
        sillar_webapi::settle_wasm_memory();
        let soon = Instant::now() + idle_gc::IDLE_SLACK;
        if self.next_deadline().is_none_or(|d| d > soon) && !self.collect_loaded() {
            self.collect_hidden();
        }
    }

    /// Recoge la basura que dejo cargar un documento superior, una vez por documento: el entorno
    /// de JavaScript deja al crearse tanta como lo que ocupa. Los marcos no: el de la pagina que
    /// los contiene recoge el runtime que comparten, y uno tras otro no encadenan recolecciones.
    /// Con algo a la vista, solo si no se notara. Dice si recogio.
    fn collect_loaded(&mut self) -> bool {
        let due = self.pages.iter().find(|(_, p)| !p.child && !p.frozen && p.ctx.loaded == p.ctx.doc && p.collected != p.ctx.doc);
        let Some(id) = due.map(|(id, _)| *id) else { return false };
        let seen = self.pages.values().any(|p| p.visible);
        self.collect_page(id, |p, bytes, pace| {
            p.collected = p.ctx.doc;
            !seen || pace.unnoticed(bytes)
        })
    }

    /// La pestana que se acaba de ocultar recoge si crecio bastante: ahi la pausa no se ve. No
    /// mientras haya algo a la vista en este proceso, que la sufriria. Dice si recogio.
    fn collect_hidden(&mut self) -> bool {
        if self.pages.values().any(|p| p.visible) {
            return false;
        }
        let due: Vec<PageId> = self.pages.iter().filter(|(_, p)| !p.child && !p.frozen && p.gc_on_hide).map(|(id, _)| *id).collect();
        due.into_iter().any(|id| {
            self.collect_page(id, |p, bytes, _| {
                p.gc_on_hide = false;
                idle_gc::grown(bytes, if p.gc_live.0 == p.ctx.doc { p.gc_live.1 } else { 0 })
            })
        })
    }

    /// Presta el agente a la pagina `id` y, si `wanted` (con los bytes de su heap) lo pide, recoge.
    fn collect_page(&mut self, id: PageId, wanted: impl FnOnce(&mut Page, usize, Pace) -> bool) -> bool {
        self.lend(id);
        let mut done = false;
        if let Some(p) = self.pages.get_mut(&id) {
            let bytes = p.engine.script_heap_bytes();
            done = wanted(p, bytes, self.gc_pace);
            if done {
                let began = Instant::now();
                p.engine.collect_garbage();
                self.gc_pace.learn(bytes, began.elapsed());
                p.gc_live = (p.ctx.doc, p.engine.script_heap_bytes());
                p.engine.settle(&mut p.ctx);
                Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
            }
        }
        self.give_back(id);
        done
    }

    /// Si a algun temporizador de una pagina a la vista le queda poco.
    fn timer_soon(&self) -> bool {
        let limit = Instant::now() + wait::SOON;
        self.pages.values().any(|p| p.visible && !p.frozen && p.engine.timer_due().is_some_and(|t| t < limit))
    }

    fn tick_and_paint(&mut self) {
        let now = Instant::now();
        self.captures.expire(now);
        // Solo las que tengan algo que hacer: atender una de un agente presta las de los demas.
        let due = |p: &Page| {
            let tick = (p.frame && p.visible) || p.next_tick.is_some_and(|t| t <= now);
            let paint = p.visible && p.ctx.dirty && p.in_flight.is_none_or(|t| now >= t + COMMIT_TIMEOUT);
            !p.frozen && (tick || paint)
        };
        let mut ready: Vec<PageId> = self.pages.iter().filter(|(_, p)| due(p)).map(|(id, _)| *id).collect();
        // En el orden en que nacieron, no en el del mapa: lo que el navegador manda a varios
        // documentos de un agente (el estado de un registro antes que `controllerchange` a un marco)
        // se atiende en ese orden.
        ready.sort_unstable();
        for id in ready {
            self.lend(id);
            if let Some(p) = self.pages.get_mut(&id) {
                // Los fotogramas de animacion van al ritmo del monitor, no al de los mensajes.
                let frame = std::mem::take(&mut p.frame) && p.visible;
                if frame || p.next_tick.is_some_and(|t| t <= now) {
                    if frame {
                        p.ctx.raf = false;
                    }
                    p.next_tick = p.engine.tick(&mut p.ctx, now);
                    Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
                }
                if p.visible && p.ctx.dirty && p.in_flight.is_none_or(|t| now >= t + COMMIT_TIMEOUT) {
                    p.ctx.dirty = false;
                    if let Some(c) = p.engine.commit(&mut p.ctx)
                        && (c.frame.is_some() || c.order.is_some())
                    {
                        p.in_flight = Some(now);
                        let _ = self.comp.send(Msg::Commit { page: id, doc: p.ctx.doc, frame: c.frame, order: c.order });
                    }
                    Self::flush(&self.chan, &mut self.outbox, &mut p.ctx);
                }
            }
            self.give_back(id);
        }
        self.report_left_behind();
        for (id, p) in self.pages.iter_mut().filter(|(_, p)| !p.frozen) {
            // Despues del fotograma entregado: el compositor las manda cuando los marcos ya estan
            // en su sitio.
            if !p.ctx.frame_acks.is_empty() && (!p.ctx.dirty || !p.visible) {
                for frame in p.ctx.frame_acks.drain(..) {
                    let ack = ToBrowser::FrameFullscreen { page: *id, doc: p.ctx.doc, frame, on: true };
                    let _ = self.comp.send(Msg::AfterFrame(*id, ack));
                }
            }
            if p.ctx.raf && p.visible && !std::mem::replace(&mut p.asked, true) {
                let _ = self.comp.send(Msg::WantTick(*id));
            }
        }
    }
}

/// Los datos de un mensaje de ventana o puerto: los que trae o, si llego sin ellos, los de sus
/// trozos.
fn joined(parts: &mut Vec<u8>, data: Bytes) -> Bytes {
    let held = std::mem::take(parts);
    if data.0.is_empty() { Bytes(held) } else { data }
}

/// Empieza el documento `doc` de una pagina. El anterior se retira antes, aun con su
/// identidad: lo que pidan sus oyentes de `unload` sale en su nombre (y el navegador, que ya
/// cambio de documento, lo descarta), nunca en el del nuevo.
/// Cambia de documento. `send` envia lo pendiente: lo que el viejo dejo al irse (sus ultimas
/// escrituras y balizas) sale antes de empezar el nuevo, que al cargar puede hablar con el
/// navegador sin pasar por la cola (la consulta de WebGL); con el primer mensaje del nuevo, el
/// navegador da por acabado el viejo y no le admite nada mas.
fn start_document(
    e: &mut dyn PageEngine,
    h: &mut PageCtx,
    doc: DocumentId,
    response: &sillar_protocol::ResponseHead,
    secure_context: bool,
    send: impl FnOnce(&mut PageCtx),
) {
    e.unload_document(h);
    send(h);
    h.doc = doc;
    h.dirty = true;
    e.load_document(h, doc, response, secure_context);
}

/// Lo que hace el hilo lector con un mensaje del navegador.
#[derive(Debug, PartialEq)]
enum Incoming {
    /// Solo para el compositor.
    Compositor(ToRenderer),
    /// Para el compositor y el motor.
    Both(ToRenderer),
    /// Para el motor.
    Engine(ToRenderer),
}

fn incoming(gate: &formats::Gate, m: ToRenderer) -> Incoming {
    if let ToRenderer::MediaFormats { formats } = &m {
        gate.deliver(formats);
    }
    match compositor::route(&m) {
        Some(true) => Incoming::Compositor(m),
        Some(false) => Incoming::Both(m),
        None => Incoming::Engine(m),
    }
}

/// Evento de un reproductor. Solo los del documento actual: los numeros de reproductor se
/// repiten en cada documento, y uno tardio del anterior no debe llegar al del nuevo.
fn media_event(e: &mut dyn PageEngine, h: &mut PageCtx, doc: DocumentId, player: PlayerId, event: sillar_protocol::MediaEvent) {
    if doc == h.doc {
        e.media_event(h, player, event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_protocol::{BroadcastOp, StorageOp};

    /// La entrada que espera retrasa el fotograma y las tareas, pero no para siempre.
    #[test]
    fn input_that_never_stops_does_not_hold_back_the_frame_forever() {
        let ms = Duration::from_millis(1);
        assert!(!drain_done(1, Duration::ZERO, || false), "queda margen");
        assert!(drain_done(1, DRAIN_BUDGET + ms, || false));
        assert!(drain_done(257, Duration::ZERO, || false));
        assert!(!drain_done(257, DRAIN_BUDGET + ms, || true), "la entrada va antes que el fotograma");
        assert!(drain_done(2, INPUT_STARVATION + ms, || true), "hasta un limite");
    }

    #[test]
    fn edit_commands_keep_their_place_among_input() {
        use sillar_protocol::{Bytes, ClipboardData, EditCommand, InputEvent, Modifiers};
        let msg = |m| Wake::Message(m);
        let key = |key| {
            msg(ToRenderer::Input {
                page: 1,
                doc: 1,
                event: InputEvent::Key { key, scancode: 0, pressed: true, repeat: false, mods: Modifiers::default(), ask: 0 },
            })
        };
        let edit = |command_id| msg(ToRenderer::Edit { page: 1, command: EditCommand::Copy, command_id, data: ClipboardData::default() });
        let net = || msg(ToRenderer::NetData { page: 1, request: 1, data: Bytes(Vec::new()) });
        let pixels = || msg(ToRenderer::ClipboardPixels { page: 1, data: Bytes(Vec::new()) });
        let name = |w: &Wake| match w {
            Wake::Message(ToRenderer::Input { event: InputEvent::Key { key, .. }, .. }) => format!("k{key}"),
            Wake::Message(ToRenderer::Edit { command_id, .. }) => format!("e{command_id}"),
            Wake::Message(ToRenderer::NetData { .. }) => "net".into(),
            Wake::Message(ToRenderer::Ping { .. }) => "ping".into(),
            _ => "pixels".into(),
        };
        let order = |list: Vec<Wake>| {
            let mut q: VecDeque<Wake> = list.into();
            std::iter::from_fn(|| next(&mut q)).map(|w| name(&w)).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(order(vec![net(), key(1), edit(1), key(2), edit(2)]), "k1 e1 k2 e2 net");
        assert_eq!(order(vec![net(), pixels(), edit(1), key(1)]), "net pixels e1 k1");
        // El `Ping` que confirma una entrada va tras ella y por delante de la red.
        let ping = || msg(ToRenderer::Ping { seq: 1 });
        assert_eq!(order(vec![net(), key(1), ping()]), "k1 ping net");
        assert_eq!(order(vec![net(), ping(), key(1)]), "ping k1 net");
    }

    /// Cortado el canal con el navegador, el hilo lector termina las esperas de WebGL en curso (no
    /// tienen plazo de reloj: sin el aviso, el hilo que espera se quedaria colgado para siempre) y
    /// pide al hilo principal que cierre.
    #[test]
    fn cutting_the_browser_channel_ends_webgl_waits() {
        let (mine, browser) = Channel::pair().unwrap();
        let mine = Arc::new(mine);
        webgl::install(mine.clone());
        let (comp, _comp_rx) = mpsc::channel();
        let (tx, rx) = wait::channel();
        let reader = std::thread::spawn({
            let mine = mine.clone();
            move || read_browser(&mine, &wasm_memory::Waiting::default(), &comp, &tx, &AtomicI32::new(0))
        });
        let (done, waited) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send(webgl::link().unwrap().video_pixels(1, 1, 1));
        });
        // La peticion ya salio: la espera esta en curso. Se corta el canal sin contestar.
        assert!(matches!(ToBrowser::decode(&browser.recv().unwrap()), Ok(ToBrowser::Gl { .. })));
        drop(browser);
        // El tope solo corta un cuelgue: con el aviso, acaba en el acto.
        assert_eq!(waited.recv_timeout(Duration::from_secs(60)), Ok(None), "la espera de WebGL acaba sin respuesta");
        reader.join().unwrap();
        assert!(matches!(rx.recv_timeout(Duration::from_secs(60), false), Ok(Wake::Message(ToRenderer::Shutdown {}))));
    }
    /// Un mensaje que no se puede leer no es un cierre normal: el lector devuelve el codigo de
    /// salida, que dice de que clase era, y no pide cerrar (seria salir con 0).
    #[test]
    fn an_unreadable_message_has_its_own_exit_code() {
        let read = |sent: Option<Vec<u8>>| {
            let (mine, browser) = Channel::pair().unwrap();
            let (comp, _comp_rx) = mpsc::channel();
            let (tx, rx) = wait::channel();
            match sent {
                Some(data) => browser.send(&data).unwrap(),
                None => drop(browser),
            }
            let salida = AtomicI32::new(0);
            let code = read_browser(&mine, &wasm_memory::Waiting::default(), &comp, &tx, &salida);
            (code, rx.try_recv().is_ok(), salida.into_inner())
        };
        // Tiempos desordenados: la conexion empieza antes de acabar la resolucion.
        let marks = vec![0, 0, 1, 2, 9, 3, 10, 0, 11, 0, 12];
        let timing =
            sillar_protocol::ResourceTiming { marks, next_hop_protocol: "h2".into(), from_cache: false, timing_allow_passed: true, ..Default::default() };
        let head = ResponseHead {
            url: "https://example.test/secreto".into(),
            status: 200,
            status_text: "OK".into(),
            content_type: "text/html".into(),
            headers: Vec::new(),
            kind: ResponseKind::Basic,
            redirected: false,
        };
        let bad = ToRenderer::NetResponse { page: PAGE, request: 1, head, timing: Box::new(timing) };
        assert!(ToRenderer::decode(&bad.encode()).is_err());
        let (code, asked_to_close, _) = read(Some(bad.encode()));
        assert_eq!((code.and_then(ToRenderer::unreadable_kind), asked_to_close), (Some("NetResponse"), false));
        // Ni siquiera un mensaje.
        let (code, _, _) = read(Some(vec![1]));
        assert_eq!(code.and_then(ToRenderer::unreadable_kind), Some("desconocido"));
        // Cortar el canal si es un cierre normal: se pide cerrar, y el codigo dice que fue el canal.
        assert_eq!(read(None), (None, true, SALIDA_CANAL));
        assert_eq!(ToRenderer::unreadable_kind(0), None);
        assert_eq!(ToRenderer::unreadable_kind(0xC000_0005), None);
    }

    use sillar_protocol::{ResponseHead, ResponseKind};

    const PAGE: PageId = 7;

    /// Los formatos que llegan por el canal se entregan a la espera, y los `Ping` van siempre al
    /// motor: solo el puede decir que la entrada anterior se atendio.
    #[test]
    fn the_reader_delivers_formats_and_leaves_pings_to_the_engine() {
        let g = formats::Gate::new();
        let ping = || ToRenderer::Ping { seq: 3 };
        assert_eq!(incoming(&g, ping()), Incoming::Engine(ping()));
        let other = formats::Gate::new();
        assert!(matches!(incoming(&other, ToRenderer::MediaFormats { formats: vec![sillar_media::mime::GPU_DECIDED.to_string()] }), Incoming::Engine(_)));
        assert!(other.wait_decided(std::time::Duration::ZERO, std::time::Duration::ZERO, || {}).is_some_and(|f| f.gpu_decided()));
        assert_eq!(incoming(&g, ToRenderer::FrameTick { page: 1 }), Incoming::Compositor(ToRenderer::FrameTick { page: 1 }));
        let shown = || ToRenderer::Visibility { page: 1, visible: true, background: false };
        assert_eq!(incoming(&g, shown()), Incoming::Both(shown()));
    }

    fn engine() -> (Box<dyn PageEngine>, PageCtx) {
        let fonts = Arc::new(FontDb::new(Vec::new(), Arc::new(sillar_text::db::DirSource::new(std::path::Path::new("."))), 1 << 20));
        let e = page::create(EngineInit {
            page: PAGE,
            fonts: fonts.clone(),
            width: 400,
            height: 300,
            scale: 1.0,
            zoom: 1.0,
            visible: true,
            background: false,
            scheme: ColorScheme::Light,
            waker: Arc::new(|| {}),
            environment: Arc::default(),
            wire: None,
        });
        (e, PageCtx::for_test(PAGE, 0, fonts))
    }

    /// Carga `html` como documento `doc` de `url`, con lo que el navegador concede antes.
    /// `data`: cookies y localStorage que el navegador concede al documento.
    fn load(e: &mut dyn PageEngine, h: &mut PageCtx, doc: DocumentId, url: &str, framed: bool, data: (&str, &[(&str, &str)]), html: &str) {
        let (cookies, local) = data;
        let origin = sillar_url::Url::parse(url).unwrap().origin().serialize();
        e.script_context(
            h,
            ScriptContext {
                doc,
                enabled: true,
                cookies_allowed: true,
                data_blocked: false,
                cookies: cookies.into(),
                local: local.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
                session: None,
                visited: Vec::new(),
                referrer: String::new(),
                history_length: 1,
                history: Default::default(),
                time_origin_ms: 0,
                navigation: sillar_protocol::ResourceTiming {
                    marks: Vec::new(),
                    next_hop_protocol: String::new(),
                    from_cache: false,
                    timing_allow_passed: false,
                    ..Default::default()
                },
                navigation_kind: 0,
                redirects: 0,
                permissions: 0,
                cross_origin_isolated: false,
                features: sillar_protocol::frame_features::ALL,
                sandbox: 0,
                inherited: None,
            },
        );
        if framed {
            e.frame_context(
                h,
                engine::FrameContext {
                    doc,
                    tab: 1,
                    depth: 1,
                    ancestors: Vec::new(),
                    origin,
                    base: String::new(),
                    name: String::new(),
                    cookies_blocked: false,
                    look: Default::default(),
                    link: None,
                },
            );
        }
        let head = ResponseHead {
            url: url.into(),
            status: 200,
            status_text: "OK".into(),
            content_type: "text/html; charset=utf-8".into(),
            headers: Vec::new(),
            kind: ResponseKind::Basic,
            redirected: false,
        };
        start_document(e, h, doc, &head, true, |_| {});
        e.settle(h);
        e.document_data(h, html.as_bytes());
        e.settle(h);
        e.document_end(h, None);
        e.settle(h);
        // El `/favicon.ico` que pide el motor tras `load` no es del script: estas pruebas miran lo
        // que sale por el documento.
        h.out.retain(|m| !matches!(m, ToBrowser::Fetch { destination: sillar_protocol::Destination::Favicon, .. }));
    }

    fn console(out: &[ToBrowser], doc: DocumentId) -> Vec<String> {
        out.iter()
            .filter_map(|m| match m {
                ToBrowser::Console { doc: d, message, .. } if *d == doc => Some(message.clone()),
                _ => None,
            })
            .collect()
    }

    /// Al navegar a otro origen del mismo sitio (la misma pagina del renderer), lo que el
    /// documento viejo hace al irse (`pagehide`, `visibilitychange`, `unload`) ve sus propios datos y
    /// nada sale en nombre del nuevo: ni cookies, ni almacenamiento, ni red, ni mensajes, ni IDB.
    fn unload_keeps_its_identity(framed: bool) {
        let (mut e, mut h) = engine();
        let old = r#"<!DOCTYPE html><script>
            sessionStorage.setItem('s', 'viejo');
            function irse(ev) {
                console.log('visto ' + ev + ' ' + document.cookie + '|' + localStorage.getItem('k') + '|' + sessionStorage.getItem('s'));
                document.cookie = 'z' + ev + '=viejo';
                localStorage.setItem('w' + ev, 'viejo');
                sessionStorage.setItem('w' + ev, 'viejo');
                navigator.sendBeacon('/baliza-' + ev, 'x');
                fetch('/keepalive-' + ev, { method: 'POST', body: 'x', keepalive: true });
                parent.postMessage('del viejo ' + ev, '*');
                indexedDB.open('db-' + ev);
                try { new WebSocket('wss://a.ejemplo.test/ws-' + ev); } catch (e) {}
                try { document.requestStorageAccess(); } catch (e) {}
                if (ev == 'unload') location.href = '/otra';
            }
            addEventListener('beforeunload', () => irse('beforeunload'));
            addEventListener('pagehide', () => irse('pagehide'));
            document.addEventListener('visibilitychange', () => irse('visibilitychange'));
            addEventListener('unload', () => irse('unload'));
        </script>"#;
        load(e.as_mut(), &mut h, 1, "https://a.ejemplo.test/", framed, ("x=viejo", &[("k", "viejo")]), old);
        h.out.clear();
        let new = r#"<!DOCTYPE html><script>
            console.log('nuevo ' + document.cookie + '|' + localStorage.getItem('k') + '|' + sessionStorage.getItem('s') + '|'
                + localStorage.getItem('wunload') + '|' + sessionStorage.getItem('wunload'));
        </script>"#;
        load(e.as_mut(), &mut h, 2, "https://b.ejemplo.test/", framed, ("y=nuevo", &[("k", "nuevo")]), new);
        // El documento nuevo no hace nada mas que escribir en la consola: lo demas que salga en su
        // nombre seria del viejo.
        let foreign: Vec<&ToBrowser> = h
            .out
            .iter()
            .filter(|m| {
                matches!(
                    m,
                    ToBrowser::SetCookie { doc: 2, .. }
                        | ToBrowser::Storage { doc: 2, .. }
                        | ToBrowser::Fetch { doc: 2, .. }
                        | ToBrowser::PostMessage { doc: 2, .. }
                        | ToBrowser::Idb { doc: 2, .. }
                        | ToBrowser::PermissionRequest { doc: 2, .. }
                        | ToBrowser::Navigate { doc: 2, .. }
                        | ToBrowser::WsOpen { doc: 2, .. }
                )
            })
            .collect();
        assert!(
            foreign.is_empty(),
            "en nombre del nuevo: {foreign:?}; consola {:?}",
            console(&h.out, 1).into_iter().chain(console(&h.out, 2)).collect::<Vec<_>>()
        );
        // Sus escrituras salen en su nombre (el navegador las aplica con su origen): las de los
        // tres oyentes, y ninguna peticion de acceso al almacenamiento. `beforeunload` no se repite
        // al retirarlo (llega, si acaso, al empezar la navegacion).
        assert!(!h.out.iter().any(|m| matches!(m, ToBrowser::SetCookie { line, .. } if line.starts_with("zbeforeunload"))));
        for ev in ["pagehide", "visibilitychange", "unload"] {
            assert!(h.out.iter().any(|m| matches!(m, ToBrowser::SetCookie { doc: 1, line, .. } if *line == format!("z{ev}=viejo"))), "cookie de {ev}");
            assert!(
                h.out.iter().any(|m| matches!(m, ToBrowser::Storage { doc: 1, op: StorageOp::Set { key, .. }, .. } if *key == format!("w{ev}"))),
                "almacenamiento de {ev}"
            );
        }
        assert!(!h.out.iter().any(|m| matches!(m, ToBrowser::PermissionRequest { .. })));
        // El viejo solo vio lo suyo (y algo vio: los oyentes corrieron).
        let seen: Vec<String> = console(&h.out, 1).into_iter().chain(console(&h.out, 2)).filter(|m| m.starts_with("visto")).collect();
        assert!(!seen.is_empty(), "{:?}", h.out.iter().map(|m| format!("{m:?}")).collect::<Vec<_>>());
        for m in &seen {
            // Sus cookies (con las que el mismo escribio en un oyente anterior), su localStorage y
            // su sessionStorage.
            assert!(m.contains(" x=viejo") && !m.contains("nuevo") && m.ends_with("|viejo|viejo"), "{m}");
        }
        // Y el nuevo no ve lo que escribio el viejo al irse.
        let mine = console(&h.out, 2).into_iter().filter(|m| m.starts_with("nuevo")).collect::<Vec<_>>();
        assert_eq!(mine, ["nuevo y=nuevo|nuevo|null|null|null"]);
    }

    /// Un evento tardio de un reproductor del documento anterior no llega al reproductor con el
    /// mismo numero del documento nuevo; uno del nuevo, si.
    #[test]
    fn media_events_of_a_previous_document_are_dropped() {
        let (mut e, mut h) = engine();
        e.set_media_formats(&["video/mp4".to_string()]);
        let page = r#"<!DOCTYPE html><video src="v.mp4" muted></video><script>
            document.querySelector('video').addEventListener('error', ev => console.log('error ' + ev.target.error.code));
        </script>"#;
        load(e.as_mut(), &mut h, 1, "https://a.ejemplo.test/", false, ("", &[]), page);
        load(e.as_mut(), &mut h, 2, "https://a.ejemplo.test/otra", false, ("", &[]), page);
        let opened = h.out.iter().find_map(|m| match m {
            ToBrowser::MediaOpen { doc: 2, player, .. } => Some(*player),
            _ => None,
        });
        let player = opened.unwrap_or_else(|| panic!("sin reproductor: {:?}", h.out.iter().map(|m| format!("{m:?}")).collect::<Vec<_>>()));
        let errors = |h: &PageCtx| console(&h.out, 2).iter().filter(|m| m.starts_with("error")).count();
        let fail = || sillar_protocol::MediaEvent::Error { code: 4, message: "x".into() };
        media_event(e.as_mut(), &mut h, 1, player, fail());
        for _ in 0..5 {
            e.tick(&mut h, Instant::now());
        }
        assert_eq!(errors(&h), 0, "el evento del documento anterior llego al nuevo");
        media_event(e.as_mut(), &mut h, 2, player, fail());
        for _ in 0..5 {
            e.tick(&mut h, Instant::now());
        }
        assert_eq!(errors(&h), 1);
    }

    /// Lo que el documento pide con `keepalive` al irse (`sendBeacon`, `fetch`) sale en su nombre,
    /// marcado, hasta 16 peticiones y 64 KiB de cuerpos; lo demas que pida entonces no sale. La
    /// marca solo sale de lo que pidio el script, tambien mientras el documento sigue (en
    /// `beforeunload` o antes): sin ella el navegador la tiraria al pasar al documento siguiente.
    /// Ni sus peticiones normales ni las del motor la llevan.
    #[test]
    fn keepalive_requests_leave_with_the_old_document() {
        let (mut e, mut h) = engine();
        let old = r#"<!DOCTYPE html><script>
            fetch('/vivo', { keepalive: true });
            fetch('/vivo-normal');
            addEventListener('beforeunload', () => navigator.sendBeacon('/al-preguntar', 'x'));
            addEventListener('pagehide', () => {
                navigator.sendBeacon('/baliza', 'x');
                fetch('/ka', { method: 'POST', body: 'y', keepalive: true });
                fetch('/normal', { method: 'POST', body: 'z' });
                fetch('/sin', { method: 'POST', body: 'z', keepalive: false });
                new Image().src = '/imagen.png';
                try { fetch('/grande', { method: 'POST', body: 'g'.repeat(70000), keepalive: true }); } catch (e) {}
                for (let i = 0; i < 30; i++) navigator.sendBeacon('/muchas-' + i, 'x');
            });
        </script><img src="/al-cargar.png">"#;
        load(e.as_mut(), &mut h, 1, "https://a.ejemplo.test/", false, ("", &[]), old);
        // El navegador pregunta antes de dejarlo: el documento aun vive.
        e.before_unload(&mut h);
        let alive: Vec<(String, bool)> = h
            .out
            .iter()
            .filter_map(|m| match m {
                ToBrowser::Fetch { url, keepalive, .. } => Some((url.clone(), *keepalive)),
                _ => None,
            })
            .collect();
        let marked: Vec<&str> = alive.iter().filter(|(_, k)| *k).map(|(u, _)| u.rsplit('/').next().unwrap()).collect();
        assert_eq!(marked, ["vivo", "al-preguntar"], "con el documento vivo, solo lo pedido con keepalive: {alive:?}");
        assert!(alive.iter().any(|(u, k)| u.ends_with("/vivo-normal") && !k), "{alive:?}");
        h.out.clear();
        load(e.as_mut(), &mut h, 2, "https://a.ejemplo.test/otra", false, ("", &[]), "<!DOCTYPE html>");
        let gone: Vec<(String, u64, bool)> = h
            .out
            .iter()
            .filter_map(|m| match m {
                ToBrowser::Fetch { url, doc, keepalive, .. } => Some((url.clone(), *doc, *keepalive)),
                _ => None,
            })
            .collect();
        assert!(gone.iter().all(|(_, d, k)| *d == 1 && *k), "{gone:?}");
        let urls: Vec<&str> = gone.iter().map(|(u, ..)| u.rsplit('/').next().unwrap()).collect();
        let mut want = vec!["baliza", "ka"];
        let many: Vec<String> = (0..14).map(|i| format!("muchas-{i}")).collect();
        want.extend(many.iter().map(String::as_str));
        assert_eq!(urls, want);
    }

    /// Lo que pide el documento, en el orden en que sale hacia el navegador.
    fn asked(h: &PageCtx) -> Vec<String> {
        let last = |u: &str| u.rsplit('/').next().unwrap_or_default().to_string();
        h.out
            .iter()
            .filter_map(|m| match m {
                ToBrowser::SetCookie { line, .. } => Some(format!("cookie {line}")),
                ToBrowser::Storage { op: StorageOp::Set { key, .. }, .. } => Some(format!("local {key}")),
                ToBrowser::Fetch { url, .. } => Some(format!("pide {}", last(url))),
                ToBrowser::Navigate { url, .. } => Some(format!("va a {}", last(url))),
                _ => None,
            })
            .collect()
    }

    /// El navegador atiende los mensajes en el orden en que llegan y la red lee sus cookies al
    /// empezar cada peticion: lo que el script escribe tiene que salir antes que lo que pida o a
    /// donde se vaya despues, o iria sin la cookie recien puesta.
    #[test]
    fn what_a_script_writes_leaves_before_what_it_asks_for_next() {
        let (mut e, mut h) = engine();
        let page = r#"<!DOCTYPE html><body><form method="post" action="/formulario"><input name="a" value="1"></form><script>
            document.cookie = 'a=1';
            fetch('/busca');
            document.cookie = 'b=1';
            navigator.sendBeacon('/baliza', 'x');
            localStorage.setItem('clave', 'v');
            document.forms[0].submit();
        </script>"#;
        load(e.as_mut(), &mut h, 1, "https://a.ejemplo.test/", false, ("", &[]), page);
        // Las peticiones salen al acabar la tarea, asi que basta con que lo escrito antes vaya delante.
        let sent = asked(&h);
        let at = |m: &str| sent.iter().position(|s| s == m).unwrap_or_else(|| panic!("falta {m}: {sent:?}"));
        for (write, request) in [("cookie a=1", "pide busca"), ("cookie b=1", "pide baliza"), ("local clave", "va a formulario")] {
            assert!(at(write) < at(request), "{sent:?}");
        }
        assert_eq!(sent.len(), 6, "{sent:?}");

        // Con el ritmo agotado por un aluvion de escrituras, la ultima cookie tampoco se queda atras.
        let (mut e, mut h) = engine();
        let page = "<!DOCTYPE html><script>for (let i = 0; i < 1000; i++) localStorage.setItem('k' + i, ''); \
                    document.cookie = 'z=1'; location.href = '/tras';</script>";
        load(e.as_mut(), &mut h, 1, "https://a.ejemplo.test/", false, ("", &[]), page);
        let sent = asked(&h);
        assert_eq!(sent.len(), 1002);
        assert_eq!(sent[1000..], ["cookie z=1", "va a tras"]);

        let (mut e, mut h) = engine();
        let page = "<!DOCTYPE html><script>document.cookie = 'c=1'; localStorage.setItem('otra', 'v'); location.href = '/destino';</script>";
        load(e.as_mut(), &mut h, 1, "https://a.ejemplo.test/", false, ("", &[]), page);
        assert_eq!(asked(&h), ["cookie c=1", "local otra", "va a destino"]);

        // Lo que el propio analisis pide despues del script, igual.
        let (mut e, mut h) = engine();
        let page = "<!DOCTYPE html><body><script>document.cookie = 'd=1';</script><img src='/imagen'>";
        load(e.as_mut(), &mut h, 1, "https://a.ejemplo.test/", false, ("", &[]), page);
        assert_eq!(asked(&h), ["cookie d=1", "pide imagen"]);
    }

    /// Lo que el documento deja al irse se envia antes de que el nuevo empiece a cargar: despues, el
    /// navegador ya no se lo admite.
    #[test]
    fn the_old_document_is_sent_before_the_new_one_starts() {
        let (mut e, mut h) = engine();
        let old = r#"<!DOCTYPE html><script>
            addEventListener('unload', () => { navigator.sendBeacon('/adios', 'x'); localStorage.setItem('k', 'v'); });
        </script>"#;
        load(e.as_mut(), &mut h, 1, "https://a.ejemplo.test/", false, ("", &[]), old);
        h.out.clear();
        let head = ResponseHead {
            url: "https://a.ejemplo.test/otra".into(),
            status: 200,
            status_text: "OK".into(),
            content_type: "text/html; charset=utf-8".into(),
            headers: Vec::new(),
            kind: ResponseKind::Basic,
            redirected: false,
        };
        let mut sent = Vec::new();
        start_document(e.as_mut(), &mut h, 2, &head, true, |h| {
            assert_eq!(h.doc, 1, "aun habla en nombre del viejo");
            sent = std::mem::take(&mut h.out);
        });
        assert!(sent.iter().any(|m| matches!(m, ToBrowser::Fetch { doc: 1, keepalive: true, url, .. } if url.ends_with("/adios"))), "{sent:?}");
        assert!(sent.iter().any(|m| matches!(m, ToBrowser::Storage { doc: 1, op: StorageOp::Set { key, .. }, .. } if key == "k")), "{sent:?}");
        assert!(!h.out.iter().any(|m| matches!(m, ToBrowser::Fetch { .. } | ToBrowser::Storage { .. })), "{:?}", h.out);
    }

    /// Una baliza que aun esperaba sitio (demasiadas peticiones en curso) sale al irse el
    /// documento, en vez de perderse con la cola.
    #[test]
    fn a_queued_beacon_leaves_with_its_document() {
        let (mut e, mut h) = engine();
        let old = format!(
            "<!DOCTYPE html><script>for (let i = 0; i < {}; i++) fetch('/lenta-' + i); navigator.sendBeacon('/en-cola', 'x');</script>",
            sillar_engine::limits::MAX_FETCHES
        );
        load(e.as_mut(), &mut h, 1, "https://a.ejemplo.test/", false, ("", &[]), &old);
        let sent = |out: &[ToBrowser]| {
            out.iter()
                .filter_map(|m| match m {
                    ToBrowser::Fetch { url, doc: 1, keepalive: true, .. } if url.ends_with("/en-cola") => Some(()),
                    _ => None,
                })
                .count()
        };
        assert_eq!(sent(&h.out), 0, "con la cola llena aun no ha salido");
        h.out.clear();
        load(e.as_mut(), &mut h, 2, "https://a.ejemplo.test/otra", false, ("", &[]), "<!DOCTYPE html>");
        assert_eq!(sent(&h.out), 1);
    }

    /// Quien pone un oyente de `beforeunload` y se va en la misma tarea lo oye: el navegador se
    /// entera de que lo tiene antes de que le llegue la navegacion, sin la cual no pregunta.
    #[test]
    fn the_browser_hears_of_the_listener_before_the_navigation() {
        for leave in ["location.href = '/otra'", "location.reload()", "history.go(-1)", "window.close()"] {
            let (mut e, mut h) = engine();
            let page = format!("<!DOCTYPE html><script>addEventListener('beforeunload', () => {{}}); {leave};</script>");
            load(e.as_mut(), &mut h, 1, "https://a.ejemplo.test/", false, ("", &[]), &page);
            let told = h.out.iter().position(|m| matches!(m, ToBrowser::BeforeUnloadListeners { any: true, .. }));
            let left = h
                .out
                .iter()
                .position(|m| matches!(m, ToBrowser::Navigate { .. } | ToBrowser::Reload { .. } | ToBrowser::HistoryGo { .. } | ToBrowser::Window { .. }));
            assert!(told.is_some() && left.is_none_or(|left| told < Some(left)), "{leave}: {:?}", h.out);
        }
    }

    #[test]
    fn unload_keeps_its_identity_top_level() {
        unload_keeps_its_identity(false);
    }

    #[test]
    fn unload_keeps_its_identity_in_a_frame() {
        unload_keeps_its_identity(true);
    }

    /// Un proceso sin bucle: se le dan a mano los mensajes del navegador y se recoge lo que manda.
    fn process() -> (Process, mpsc::Receiver<ToBrowser>, mpsc::Receiver<Msg>) {
        let (mine, browser) = Channel::pair().unwrap();
        let (comp, comp_rx) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(data) = browser.recv() {
                let Ok(m) = ToBrowser::decode(&data) else { break };
                if tx.send(m).is_err() {
                    break;
                }
            }
        });
        let fonts = Arc::new(FontDb::new(Vec::new(), Arc::new(sillar_text::db::DirSource::new(std::path::Path::new("."))), 1 << 20));
        let p = Process {
            chan: Arc::new(mine),
            comp,
            positions: Default::default(),
            fonts,
            pages: HashMap::new(),
            factory: page::create,
            scheme: ColorScheme::Light,
            waker: Arc::new(|| {}),
            environment: Arc::default(),
            formats: Vec::new(),
            agents: Vec::new(),
            outbox: Outbox::default(),
            gc_pace: Default::default(),
            captures: Default::default(),
            abandoned: Default::default(),
        };
        (p, rx, comp_rx)
    }

    /// Lo que dice el navegador del documento que carga la pagina `page`.
    struct Opened<'a> {
        page: PageId,
        doc: DocumentId,
        url: &'a str,
        agent: u64,
        isolated: bool,
        /// Si es un marco: la pagina que lo contiene y el origen que le da el navegador.
        frame: Option<(PageId, &'a str)>,
        html: &'a str,
    }

    fn open(p: &mut Process, o: Opened) {
        let Opened { page, doc, url, agent, isolated, frame, html } = o;
        p.handle(ToRenderer::CreatePage { page, width: 200, height: 200, scale: 1.0, zoom: 1.0, visible: true, background: false });
        p.handle(ToRenderer::ScriptContext {
            page,
            doc,
            enabled: true,
            cookies_allowed: true,
            data_blocked: false,
            cookies: String::new(),
            local: Vec::new(),
            session: Default::default(),
            visited: Vec::new(),
            referrer: String::new(),
            history: Default::default(),
            history_length: 1,
            time_origin_ms: 0,
            navigation: Box::new(sillar_protocol::ResourceTiming {
                marks: Vec::new(),
                next_hop_protocol: String::new(),
                from_cache: false,
                timing_allow_passed: false,
                ..Default::default()
            }),
            navigation_kind: 0,
            redirects: 0,
            permissions: 0,
            cross_origin_isolated: isolated,
            features: sillar_protocol::frame_features::ALL,
            agent,
            sandbox: 0,
            inherited_origin: String::new(),
            inherited_base: String::new(),
        });
        if let Some((tab, origin)) = frame {
            p.handle(ToRenderer::FrameContext {
                page,
                doc,
                tab,
                depth: 1,
                ancestors: Vec::new(),
                origin: origin.into(),
                base: String::new(),
                name: String::new(),
                cookies_blocked: false,
                look: Default::default(),
                parent: tab,
                key: 0,
                frame: page,
            });
        }
        let response = ResponseHead {
            url: url.into(),
            status: 200,
            status_text: "OK".into(),
            content_type: "text/html; charset=utf-8".into(),
            headers: Vec::new(),
            kind: ResponseKind::Basic,
            redirected: false,
        };
        p.handle(ToRenderer::LoadDocument { page, doc, response, secure_context: true });
        p.handle(ToRenderer::DocumentData { page, doc, data: sillar_protocol::Bytes(html.into()) });
        p.handle(ToRenderer::DocumentEnd { page, doc, error: None });
    }

    /// Evalua `code` en la pagina y devuelve el resultado y lo que se mando antes.
    fn ask(p: &mut Process, out: &mpsc::Receiver<ToBrowser>, page: PageId, code: &str) -> (String, Vec<ToBrowser>) {
        p.handle(ToRenderer::TestEval { page, code: code.into() });
        let mut before = Vec::new();
        loop {
            // El plazo solo corta un cuelgue: la respuesta ya salio.
            match out.recv_timeout(Duration::from_secs(60)).expect("respuesta a TestEval") {
                ToBrowser::Console { page: from, message, .. } if from == page && message.starts_with("[js] ") => {
                    return (message[5..].to_string(), before);
                }
                m => before.push(m),
            }
        }
    }

    /// El que se va con ficha y lo pide deja su captura en el proceso, y el documento que llega
    /// con ella se la lleva.
    #[test]
    fn a_capture_waits_in_the_process_for_the_document_that_follows() {
        let (mut p, _out, _comp) = process();
        let plain = "<!DOCTYPE html><p>x";
        let opted = "<!DOCTYPE html><style>@view-transition { navigation: auto }</style><p>x";
        for (page, doc, html) in [(1, 1, opted), (2, 2, plain)] {
            open(&mut p, Opened { page, doc, url: "https://a.ejemplo.test/", agent: 4 + doc, isolated: false, frame: None, html });
        }
        // Su primer paso de renderizado.
        for page in p.pages.values_mut() {
            page.next_tick = Some(Instant::now());
        }
        p.tick_and_paint();
        let swap = |p: &mut Process, page, transition| p.handle(ToRenderer::Swap { page, kind: 0, to: None, transition });
        swap(&mut p, 2, 7);
        swap(&mut p, 1, 0);
        assert!(p.captures.deadline().is_none(), "sin pedirla o sin ficha no se captura");
        swap(&mut p, 1, 8);
        assert!(p.captures.deadline().is_some());
        // Quien llega con otra ficha no se la lleva; con la suya, si.
        let arrive = |p: &mut Process, doc, transition| {
            p.handle(ToRenderer::TransitionInbound { page: 2, transition });
            let response = ResponseHead {
                url: "https://a.ejemplo.test/dos".into(),
                status: 200,
                status_text: "OK".into(),
                content_type: "text/html".into(),
                headers: Vec::new(),
                kind: ResponseKind::Basic,
                redirected: false,
            };
            p.handle(ToRenderer::LoadDocument { page: 2, doc, response, secure_context: true });
        };
        arrive(&mut p, 3, 9);
        assert!(p.captures.deadline().is_some());
        arrive(&mut p, 4, 8);
        assert!(p.captures.deadline().is_none());
    }

    /// La basura de cargar se recoge una vez por documento superior ya cargado: ni antes de
    /// `load` ni en un marco.
    #[test]
    fn garbage_is_collected_once_after_load_and_only_for_top_documents() {
        const TOP: PageId = 7;
        const CHILD: PageId = 8;
        let (mut p, out, _comp) = process();
        p.handle(ToRenderer::CreatePage { page: 9, width: 200, height: 200, scale: 1.0, zoom: 1.0, visible: true, background: false });
        assert!(!p.collect_loaded(), "sin documento");
        p.handle(ToRenderer::ClosePage { page: 9 });
        let html = "<!DOCTYPE html><body><iframe src='/hijo'></iframe><script>var a = [1];</script>";
        open(&mut p, Opened { page: TOP, doc: 1, url: "https://a.ejemplo.test/", agent: 5, isolated: false, frame: None, html });
        let (_, sent) = ask(&mut p, &out, TOP, "1");
        assert!(!p.collect_loaded(), "el marco aun no cargo, ni `load`");
        let key = sent.iter().find_map(|m| match m {
            ToBrowser::FrameNavigate { frame, .. } => Some(*frame),
            _ => None,
        });
        let frame = Some((TOP, "https://a.ejemplo.test"));
        let html = "<!DOCTYPE html><script>var b = [2];</script>";
        open(&mut p, Opened { page: CHILD, doc: 2, url: "https://a.ejemplo.test/hijo", agent: 5, isolated: false, frame, html });
        p.handle(ToRenderer::FrameLoaded { page: TOP, doc: 1, frame: key.expect("el marco se pidio") });
        // `load` sale en una tarea: hasta que las dos paginas lo dispararon.
        for _ in 0..10_000 {
            if p.pages[&TOP].ctx.loaded == 1 && p.pages[&CHILD].ctx.loaded == 2 {
                break;
            }
            p.tick_and_paint();
        }
        assert_eq!((p.pages[&TOP].ctx.loaded, p.pages[&CHILD].ctx.loaded), (1, 2));
        assert!(p.collect_loaded());
        assert_eq!((p.pages[&TOP].collected, p.pages[&CHILD].collected), (1, 0));
        assert!(!p.collect_loaded(), "una vez por documento, y el marco nunca");
    }

    /// Una pagina con un heap grande a la vista no se recoge tras `load` (la pausa se notaria):
    /// al ocultarse, si crecio, y no mientras se vea otra de su proceso.
    #[test]
    fn a_large_heap_is_collected_when_its_tab_hides_not_while_seen() {
        const PAGE: PageId = 7;
        const OTHER: PageId = 9;
        let html = "<!DOCTYPE html><script>var keep = []; for (let i = 0; i < 200000; i++) keep.push({ i, name: 'n' + i });</script>";
        let hide = |p: &mut Process, page| p.handle(ToRenderer::Visibility { page, visible: false, background: true });
        let loaded = || {
            let (mut p, out, comp) = process();
            open(&mut p, Opened { page: PAGE, doc: 1, url: "https://a.ejemplo.test/", agent: 5, isolated: false, frame: None, html });
            // `load` sale en una tarea.
            for _ in 0..10_000 {
                if p.pages[&PAGE].ctx.loaded == 1 {
                    break;
                }
                p.tick_and_paint();
            }
            assert_eq!(p.pages[&PAGE].ctx.loaded, 1);
            (p, out, comp)
        };

        let (mut p, _out, _comp) = loaded();
        assert!(!p.collect_loaded(), "a la vista y grande");
        assert_eq!(p.pages[&PAGE].collected, 1, "ya se miro");
        p.handle(ToRenderer::CreatePage { page: OTHER, width: 200, height: 200, scale: 1.0, zoom: 1.0, visible: true, background: false });
        hide(&mut p, PAGE);
        assert!(!p.collect_hidden(), "hay otra a la vista");
        hide(&mut p, OTHER);
        assert!(p.collect_hidden());
        p.handle(ToRenderer::Visibility { page: PAGE, visible: true, background: false });
        hide(&mut p, PAGE);
        assert!(!p.collect_hidden(), "no ha crecido");

        // Cargada ya oculta, la pausa no se ve: se recoge tras `load`, del tamano que sea.
        let (mut p, _out, _comp) = loaded();
        hide(&mut p, PAGE);
        assert!(p.collect_loaded());
    }

    /// Lo escrito en un marco no espera su plazo si el documento de arriba se va.
    #[test]
    fn a_frame_reports_what_was_typed_when_the_tab_navigates() {
        const TOP: PageId = 7;
        const CHILD: PageId = 8;
        let (mut p, out, _comp) = process();
        let html = "<!DOCTYPE html><body><iframe src='/hijo'></iframe>";
        open(&mut p, Opened { page: TOP, doc: 1, url: "https://a.ejemplo.test/", agent: 5, isolated: false, frame: None, html });
        let (_, sent) = ask(&mut p, &out, TOP, "1");
        let key = sent.iter().find_map(|m| match m {
            ToBrowser::FrameNavigate { frame, .. } => Some(*frame),
            _ => None,
        });
        let frame = Some((TOP, "https://a.ejemplo.test"));
        let html = "<!DOCTYPE html><form><input name=q></form>";
        open(&mut p, Opened { page: CHILD, doc: 2, url: "https://a.ejemplo.test/hijo", agent: 5, isolated: false, frame, html });
        p.handle(ToRenderer::FrameLoaded { page: TOP, doc: 1, frame: key.expect("el marco se pidio") });
        ask(&mut p, &out, CHILD, "document.forms[0].q.value = 'a medias'");
        let (_, sent) = ask(&mut p, &out, TOP, "location.href = '/otra'");
        let mut sent: Vec<ToBrowser> = sent.into_iter().collect();
        // Lo que sale despues de la respuesta del script: hasta la siguiente pregunta.
        sent.extend(ask(&mut p, &out, TOP, "2").1);
        let at = |want: fn(&ToBrowser) -> bool| sent.iter().position(want);
        let leaves = at(|m| matches!(m, ToBrowser::Navigate { .. })).expect("la pestana se va");
        let typed = at(|m| matches!(m, ToBrowser::FormState { page: CHILD, state, .. } if state.controls.iter().any(|c| c.values == ["a medias"])));
        assert!(typed.is_some_and(|t| t > leaves), "{sent:?}");
    }

    const PARENT: PageId = 7;
    const CHILD: PageId = 8;

    /// Dos documentos a los que el navegador da el mismo agente: el que contiene (pagina 7) y un
    /// marco suyo (pagina 8).
    fn family(child_url: &str, child_origin: &str, child_isolated: bool) -> (Process, mpsc::Receiver<ToBrowser>, mpsc::Receiver<Msg>) {
        let (mut p, out, comp) = process();
        let html = "<!DOCTYPE html><body><iframe src='/hijo'></iframe><script>var secreto = 'del padre';</script>";
        let top = Opened { page: PARENT, doc: 1, url: "https://a.ejemplo.test/", agent: 5, isolated: false, frame: None, html };
        open(&mut p, top);
        let (_, sent) = ask(&mut p, &out, PARENT, "1");
        let key = sent.iter().find_map(|m| match m {
            ToBrowser::FrameNavigate { frame, .. } => Some(*frame),
            _ => None,
        });
        let key = key.expect("el marco se pidio");
        let html = "<!DOCTYPE html><script>var secreto = 'del hijo';</script>";
        let frame = Some((PARENT, child_origin));
        open(&mut p, Opened { page: CHILD, doc: 2, url: child_url, agent: 5, isolated: child_isolated, frame, html });
        let empty = |page, doc, self_index| ToRenderer::FrameTree {
            page,
            doc,
            self_index,
            top: Vec::new(),
            parent: Vec::new(),
            children: Vec::new(),
            same_top: None,
            same_parent: None,
            same_siblings: Vec::new(),
            same_children: Vec::new(),
            same_grandchildren: Vec::new(),
            alive: Vec::new(),
            next_frame: 1,
            elsewhere: Vec::new(),
        };
        let mut tree = empty(PARENT, 1, 0);
        if let ToRenderer::FrameTree { children, same_children, .. } = &mut tree {
            (*children, *same_children) = (vec![(key, Vec::new())], vec![(key, CHILD)]);
        }
        p.handle(tree);
        let mut tree = empty(CHILD, 2, 0);
        if let ToRenderer::FrameTree { parent, same_top, same_parent, .. } = &mut tree {
            (*parent, *same_top, *same_parent) = (vec![String::new()], Some(PARENT), Some((PARENT, key)));
        }
        p.handle(tree);
        // El marco ya cargo: deja de verse su documento inicial.
        p.handle(ToRenderer::FrameLoaded { page: PARENT, doc: 1, frame: key });
        // Aqui el motor no despierta a nadie: se hace a mano.
        p.wake(Wake::Engine, &AtomicBool::new(false));
        p.tick_and_paint();
        (p, out, comp)
    }

    /// Lo que cada documento de [`family`] lee del otro.
    fn reach_between(child_url: &str, child_origin: &str, child_isolated: bool) -> (String, String) {
        let (mut p, out, _comp) = family(child_url, child_origin, child_isolated);
        let read = |w: &str| format!("(() => {{ try {{ return String({w}.secreto); }} catch (e) {{ return e.name; }} }})()");
        let from_child = ask(&mut p, &out, CHILD, &read("parent")).0;
        let from_parent = ask(&mut p, &out, PARENT, &read("frames[0]")).0;
        (from_child, from_parent)
    }

    /// Lo que un script escribe sale al escribirlo, por delante de lo que venga despues: lo que pida
    /// cualquier otro documento de su agente, o un dialogo que pare el hilo.
    #[test]
    fn a_write_leaves_before_whatever_any_document_asks_for_next() {
        let (mut p, out, _comp) = family("https://a.ejemplo.test/hijo", "https://a.ejemplo.test", false);
        let code = "console.log('despues'); frames[0].document.cookie = 'marco=1'; frames[0].localStorage.setItem('clave', 'v'); location.href = '/otra'; 1";
        let (_, mut sent) = ask(&mut p, &out, PARENT, code);
        while !sent.iter().any(|m| matches!(m, ToBrowser::Navigate { .. })) {
            // El plazo solo corta un cuelgue.
            sent.push(out.recv_timeout(Duration::from_secs(60)).expect("la navegacion"));
        }
        let at = |want: fn(&ToBrowser) -> bool| sent.iter().position(want).unwrap_or_else(|| panic!("{sent:?}"));
        let cookie = at(|m| matches!(m, ToBrowser::SetCookie { page: CHILD, doc: 2, line } if line == "marco=1"));
        let stored = at(|m| matches!(m, ToBrowser::Storage { page: CHILD, doc: 2, .. }));
        // La consola sale al acabar la tarea: las escrituras no la esperan.
        let later = at(|m| matches!(m, ToBrowser::Console { message, .. } if message == "despues"));
        assert!(cookie < later && stored < later, "{sent:?}");
        let leaves = at(|m| matches!(m, ToBrowser::Navigate { .. }));
        assert!(cookie < leaves && stored < leaves, "{sent:?}");
    }

    /// Los documentos de un origen en un proceso comparten `localStorage`: un marco, y otra
    /// pestana con su propio agente. `sessionStorage` sigue siendo de cada uno.
    #[test]
    fn documents_of_an_origin_read_each_others_local_storage_at_once() {
        const TAB: PageId = 9;
        let (mut p, out, _comp) = family("https://a.ejemplo.test/hijo", "https://a.ejemplo.test", false);
        let html = "<!DOCTYPE html>";
        open(&mut p, Opened { page: TAB, doc: 3, url: "https://a.ejemplo.test/otra", agent: 6, isolated: false, frame: None, html });
        let write = "frames[0].localStorage.setItem('clave', 'del marco'); sessionStorage.setItem('suya', '1'); localStorage.getItem('clave')";
        assert_eq!(ask(&mut p, &out, PARENT, write).0, "del marco");
        let read = "localStorage.getItem('clave') + ' ' + localStorage.length + ' ' + sessionStorage.getItem('suya')";
        assert_eq!(ask(&mut p, &out, TAB, read).0, "del marco 1 null");
        ask(&mut p, &out, TAB, "localStorage.removeItem('clave'); 1");
        assert_eq!(ask(&mut p, &out, CHILD, "String(localStorage.getItem('clave'))").0, "null");
    }

    /// El agente lo pone el navegador, pero un documento de otro origen o de otro aislamiento no
    /// entra en el aunque lo traiga: ninguno alcanza al otro.
    #[test]
    fn a_document_of_another_origin_or_isolation_stays_out_of_the_agent() {
        let same = reach_between("https://a.ejemplo.test/hijo", "https://a.ejemplo.test", false);
        assert_eq!(same, ("del padre".to_string(), "del hijo".to_string()), "control");
        let other = reach_between("https://b.ejemplo.test/hijo", "https://b.ejemplo.test", false);
        assert_eq!(other, ("SecurityError".to_string(), "SecurityError".to_string()), "otro origen");
        let isolated = reach_between("https://a.ejemplo.test/hijo", "https://a.ejemplo.test", true);
        assert_eq!(isolated, ("SecurityError".to_string(), "SecurityError".to_string()), "otro aislamiento");
    }

    /// Lo que los documentos de [`family`] piden al navegador, en el orden en que le llega: de que
    /// pagina es cada cosa y que es.
    fn asked_in_order(sent: &[ToBrowser]) -> Vec<String> {
        let last = |u: &str| u.rsplit('/').next().unwrap_or_default().to_string();
        sent.iter()
            .filter_map(|m| match m {
                ToBrowser::Fetch { page, url, .. } => Some(format!("{page} pide {}", last(url))),
                ToBrowser::Broadcast { page, op: BroadcastOp::Post { .. }, .. } => Some(format!("{page} mensaje")),
                ToBrowser::Navigate { page, url, .. } => Some(format!("{page} va a {}", last(url))),
                ToBrowser::SameDocumentNavigation { page, replace: false, .. } => Some(format!("{page} historial")),
                ToBrowser::HistoryGo { page, .. } => Some(format!("{page} recorre")),
                ToBrowser::SetCookie { page, line, .. } => Some(format!("{page} cookie {line}")),
                ToBrowser::Storage { page, op: StorageOp::Set { key, .. }, .. } => Some(format!("{page} local {key}")),
                _ => None,
            })
            .collect()
    }

    /// Ejecuta `code` en el documento que contiene, con `hijo` definido en su marco, y devuelve lo
    /// que se mando antes de la respuesta.
    fn run_in_both(child: &str, code: &str) -> Vec<String> {
        let (mut p, out, _comp) = family("https://a.ejemplo.test/hijo", "https://a.ejemplo.test", false);
        ask(&mut p, &out, CHILD, &format!("{child}; 1"));
        let (result, mut sent) = ask(&mut p, &out, PARENT, &format!("{code}; 'hecho'"));
        assert_eq!(result, "hecho");
        // Lo apartado sale al acabar el turno, detras de la respuesta.
        sent.extend(until_mark(&mut p, &out));
        asked_in_order(&sent)
    }

    /// Lo que se haya mandado hasta ahora, leido hasta una marca.
    fn until_mark(p: &mut Process, out: &mpsc::Receiver<ToBrowser>) -> Vec<ToBrowser> {
        p.send(&ToBrowser::Pong { seq: 77 });
        let mut sent = Vec::new();
        loop {
            match out.recv_timeout(Duration::from_secs(60)).expect("marca") {
                ToBrowser::Pong { seq: 77 } => return sent,
                m => sent.push(m),
            }
        }
    }

    /// El codigo de un documento llama al de otro de su agente: lo que pide cada uno sale en el orden
    /// en que se ejecuto, no cuando le toca a su pagina, y nunca detras de lo que venga despues.
    #[test]
    fn what_a_neighbour_asks_for_leaves_before_what_is_asked_later() {
        let sent = run_in_both("window.hijo = () => fetch('/b1')", "frames[0].hijo(); fetch('/a1')");
        assert_eq!(sent, ["8 pide b1", "7 pide a1"]);
    }

    /// Lo del primero, pedido antes de entrar en el vecino, sale antes que lo del vecino; tambien
    /// en llamadas anidadas, del uno al otro y vuelta.
    #[test]
    fn nested_calls_between_documents_keep_the_order_they_ran_in() {
        let child = "window.hijo = () => { fetch('/b1'); parent.fetch('/a2'); fetch('/b2'); parent.otra(); fetch('/b3'); }";
        let code = "window.otra = () => { fetch('/a3'); frames[0].fetch('/b-dentro'); fetch('/a4'); }; \
                    fetch('/a1'); frames[0].hijo(); fetch('/a5')";
        let sent = run_in_both(child, code);
        let want = ["7 pide a1", "8 pide b1", "7 pide a2", "8 pide b2", "7 pide a3", "8 pide b-dentro", "7 pide a4", "8 pide b3", "7 pide a5"];
        assert_eq!(sent, want);
    }

    /// Mensajes y navegacion, de los dos documentos, en su orden; las escrituras salen en el acto,
    /// por delante de lo que se pida despues, lo escriba quien lo escriba.
    #[test]
    fn cookies_storage_messages_and_navigation_of_both_documents_keep_their_order() {
        let child = "window.canal = new BroadcastChannel('hijo'); window.hijo = () => { canal.postMessage('b'); \
                     document.cookie = 'b=1'; localStorage.setItem('kb', '1'); canal.postMessage('b'); }";
        let code = "const canal = new BroadcastChannel('padre'); document.cookie = 'a=1'; canal.postMessage('a'); frames[0].hijo(); \
                    canal.postMessage('a'); document.cookie = 'a=2'; frames[0].canal.postMessage('b'); location.href = '/otra'";
        let sent = run_in_both(child, code);
        let writes: Vec<&str> = sent.iter().map(String::as_str).filter(|s| s.contains("cookie") || s.contains("local")).collect();
        assert_eq!(writes, ["7 cookie a=1", "8 cookie b=1", "8 local kb", "7 cookie a=2"]);
        let rest: Vec<&str> = sent.iter().map(String::as_str).filter(|s| !s.contains("cookie") && !s.contains("local")).collect();
        assert_eq!(rest, ["7 mensaje", "8 mensaje", "8 mensaje", "7 mensaje", "8 mensaje", "7 va a otra"]);
        let at = |m: &str| sent.iter().position(|s| s == m).unwrap_or_else(|| panic!("falta {m}: {sent:?}"));
        assert!(at("8 cookie b=1") < at("7 va a otra") && at("7 cookie a=2") < at("7 va a otra"), "{sent:?}");
    }

    /// `window.stop()` alcanza lo que el documento iba a navegar aunque ya estuviera apartado porque
    /// otro pidio algo despues.
    #[test]
    fn stop_reaches_a_navigation_already_set_aside() {
        let child = "window.hijo = () => fetch('/b1')";
        let sent = run_in_both(child, "location.assign('/x'); frames[0].hijo(); window.stop(); fetch('/a1')");
        assert_eq!(sent, ["8 pide b1", "7 pide a1"]);
    }

    /// Alternar mil veces entre los dos no pierde ni desordena nada.
    #[test]
    fn a_thousand_messages_alternating_between_documents_arrive_in_turns() {
        let child = "window.canal = new BroadcastChannel('hijo')";
        let code = "const canal = new BroadcastChannel('padre'); for (let i = 0; i < 500; i++) { canal.postMessage(i); frames[0].canal.postMessage(i); }";
        let sent = run_in_both(child, code);
        assert_eq!(sent.len(), 1000);
        assert!(sent.chunks(2).all(|p| p == ["7 mensaje", "8 mensaje"]), "{:?}", &sent[..sent.len().min(12)]);
    }

    /// Lo que sigue apartado al agotar las vueltas de un turno sale en las siguientes, sin que llegue
    /// nada mas del navegador.
    #[test]
    fn a_synchronous_ping_pong_longer_than_a_turn_still_goes_out_whole() {
        // Un script de una URL `data:` se sirve en el renderer: atender la peticion lo ejecuta en el
        // acto, y el pide el siguiente.
        let pide = "window.pide = (f, n) => { window['f' + n] = f; const s = document.createElement('script'); \
                    s.src = 'data:text/javascript,f' + n + '()'; document.documentElement.append(s); }";
        let child = format!(
            "window.canal = new BroadcastChannel('hijo'); let m = 0; {pide}; \
             window.salta = () => pide(() => {{ parent.salta(); canal.postMessage('c'); }}, ++m)"
        );
        let code = format!(
            "const canal = new BroadcastChannel('padre'); let n = 0; {pide}; \
             window.salta = () => {{ if (++n <= 30) pide(() => {{ canal.postMessage(n); frames[0].salta(); }}, n); }}; salta()"
        );
        let (mut p, out, _comp) = family("https://a.ejemplo.test/hijo", "https://a.ejemplo.test", false);
        ask(&mut p, &out, CHILD, &format!("{child}; 1"));
        let (result, mut sent) = ask(&mut p, &out, PARENT, &format!("{code}; 'hecho'"));
        assert_eq!(result, "hecho");
        sent.extend(until_mark(&mut p, &out));
        let at_once = asked_in_order(&sent).len();
        assert!(at_once < 60, "no hizo falta otra vuelta: {at_once}");
        // El bucle principal sin mensajes del navegador.
        for _ in 0..60 {
            p.tick_and_paint();
            sent.extend(until_mark(&mut p, &out));
        }
        let sent = asked_in_order(&sent);
        assert_eq!(sent.len(), 60, "{at_once} de una vez");
        assert!(sent.chunks(2).all(|p| p == ["7 mensaje", "8 mensaje"]), "{sent:?}");
    }

    /// Los topes de lo que se pide en un turno son del agente: alternar entre los dos documentos no
    /// saca mas recorridos, navegaciones ni entradas de historial que hacerlo desde uno solo.
    #[test]
    fn alternating_between_documents_does_not_lift_the_limits_of_a_turn() {
        for (asks, what, limit) in
            [("history.go(-1)", "recorre", 16), ("location.assign('/x')", "va a", 16), ("history.pushState(null, '', '?' + i)", "historial", 64)]
        {
            let child = format!("window.pide = i => {{ {asks}; }}");
            let code = format!("for (let i = 0; i < 10000; i++) {{ {asks}; frames[0].pide(i); }}");
            let sent = run_in_both(&child, &code);
            let of = |page| sent.iter().filter(|s| s.starts_with(&format!("{page} {what}"))).count();
            assert_eq!(of(PARENT) + of(CHILD), limit, "{asks}: {} y {}", of(PARENT), of(CHILD));
            assert!(of(PARENT) > 0 && of(CHILD) > 0, "{asks}");
        }
    }
}
