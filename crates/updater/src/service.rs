//! El hilo que busca cuando toca, el que descarga y la cara que ve la interfaz. Sin permiso para
//! buscar no hay hilos.

use crate::engine::{Engine, IDLE, Setup};
#[cfg(feature = "pruebas")]
use crate::view::Stage;
use crate::view::{Status, View};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

enum Message {
    Check,
    /// El boton de bajar en una red de uso medido.
    Download,
    /// Algo ha cambiado: volver a calcular la espera.
    Wake,
    Quit,
}

#[derive(Default)]
struct Shared {
    view: Mutex<View>,
    changed: AtomicBool,
    checking: AtomicBool,
    downloading: AtomicBool,
    notice: AtomicBool,
    painted: AtomicBool,
}

/// Lo que la interfaz usa. Ninguna llamada espera a la red.
pub struct Updates {
    shared: Arc<Shared>,
    service: Option<(Arc<Engine>, Sender<Message>)>,
}

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Updates {
    /// El del programa. `test_mode`: con guion no se busca nunca. `profile`: en las pruebas del
    /// navegador, de donde sale lo que se finge.
    pub fn start(test_mode: bool, profile: Option<&std::path::Path>) -> Updates {
        #[cfg(feature = "pruebas")]
        if test_mode && let Some(view) = profile.and_then(preview) {
            let shared = Shared { view: Mutex::new(view), changed: AtomicBool::new(true), ..Shared::default() };
            return Updates { shared: Arc::new(shared), service: None };
        }
        #[cfg(not(feature = "pruebas"))]
        let _ = profile;
        Updates::with(Setup::program(test_mode))
    }

    pub(crate) fn with(setup: Setup) -> Updates {
        let shared = Arc::new(Shared::default());
        let none = |shared| Updates { shared, service: None };
        let Some(engine) = Engine::new(setup, now(), sillar_sys::random::u64().unwrap_or(0)).map(Arc::new) else {
            return none(shared);
        };
        let state = engine.load(now()).0;
        shared.notice.store(state.enabled && !state.announced, SeqCst);
        publish(&engine, &shared);
        let (tx, rx) = channel();
        let (e, s, again) = (engine.clone(), shared.clone(), tx.clone());
        if std::thread::Builder::new().name("sillar-update".into()).spawn(move || run(&e, &s, &rx, &again)).is_err() {
            return none(Arc::new(Shared::default()));
        }
        Updates { shared, service: Some((engine, tx)) }
    }

    pub fn view(&self) -> View {
        self.shared.view.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Si la vista cambio desde la ultima vez que se pregunto.
    pub fn take_changed(&self) -> bool {
        self.shared.changed.swap(false, SeqCst)
    }

    /// El interruptor. Encenderlo vale por haber visto el aviso.
    pub fn set_enabled(&self, on: bool) {
        if let Some((engine, tx)) = &self.service {
            engine.edit(now(), |s| {
                s.enabled = on;
                s.announced |= on;
            });
            engine.switched(on);
            self.shared.notice.store(false, SeqCst);
            publish(engine, &self.shared);
            let _ = tx.send(Message::Wake);
        }
    }

    /// El boton: se busca aunque este apagado.
    pub fn check_now(&self) {
        if let Some((engine, tx)) = &self.service
            && !self.shared.checking.swap(true, SeqCst)
        {
            publish(engine, &self.shared);
            let _ = tx.send(Message::Check);
        }
    }

    /// El boton de una red de uso medido: se baja la version que se ofrece.
    pub fn download_now(&self) {
        if let Some((_, tx)) = &self.service {
            let _ = tx.send(Message::Download);
        }
    }

    /// El aviso ya se ha pintado: desde ahora se puede buscar solo.
    pub fn notice_painted(&self) {
        if let Some((engine, tx)) = &self.service
            && !self.shared.painted.swap(true, SeqCst)
        {
            engine.edit(now(), |s| s.announced = true);
            let _ = tx.send(Message::Wake);
        }
    }

    pub fn dismiss_notice(&self) {
        self.shared.notice.store(false, SeqCst);
        match &self.service {
            Some((engine, _)) => publish(engine, &self.shared),
            None => {
                self.shared.view.lock().unwrap_or_else(|e| e.into_inner()).notice = false;
                self.shared.changed.store(true, SeqCst);
            }
        }
    }
}

impl Drop for Updates {
    fn drop(&mut self) {
        if let Some((engine, tx)) = &self.service {
            engine.stop();
            let _ = tx.send(Message::Quit);
        }
    }
}

/// Recalcula la vista y apunta si cambio.
fn publish(engine: &Engine, shared: &Shared) {
    let mut view = engine.view(now());
    if shared.checking.load(SeqCst) {
        view.status = Status::Checking;
    }
    view.notice = shared.notice.load(SeqCst);
    let mut held = shared.view.lock().unwrap_or_else(|e| e.into_inner());
    if *held != view {
        *held = view;
        shared.changed.store(true, SeqCst);
    }
}

fn run(engine: &Arc<Engine>, shared: &Arc<Shared>, rx: &Receiver<Message>, tx: &Sender<Message>) {
    // Si no se pudo apuntar el intento, «toca» seguiria siendo cierto: se espera.
    let mut stuck = false;
    // El usuario ha pedido algo: la descarga no espera al retraso del arranque.
    let mut asked = false;
    engine.tidy(now());
    // Lo que ya estuviera bajado se dice sin esperar a la red.
    engine.fetch_update(now(), false, &mut || publish(engine, shared));
    loop {
        publish(engine, shared);
        let mut wait = match engine.due_in(now()) {
            Some(seconds) if !stuck => Duration::from_secs(seconds).min(IDLE),
            _ => IDLE,
        };
        if !shared.downloading.load(SeqCst)
            && let Some(seconds) = engine.download_in(now())
        {
            let early = if asked { 0 } else { engine.network_from().saturating_sub(now()) };
            match seconds.max(early) {
                0 => {
                    asked = false;
                    download(engine, shared, tx);
                }
                seconds => wait = wait.min(Duration::from_secs(seconds)),
            }
        }
        let manual = match rx.recv_timeout(wait) {
            Ok(Message::Check) => true,
            Ok(Message::Download) => {
                engine.force_download(now());
                asked = true;
                false
            }
            Ok(Message::Wake) | Err(RecvTimeoutError::Timeout) => false,
            Ok(Message::Quit) | Err(RecvTimeoutError::Disconnected) => return,
        };
        stuck = false;
        if manual || engine.due_in(now()) == Some(0) {
            shared.checking.store(true, SeqCst);
            publish(engine, shared);
            stuck = !engine.check(now(), manual);
            shared.checking.store(false, SeqCst);
            engine.tidy(now());
            asked |= manual;
        }
    }
}

/// La descarga, en su hilo: buscar y el boton no esperan por ella.
fn download(engine: &Arc<Engine>, shared: &Arc<Shared>, tx: &Sender<Message>) {
    shared.downloading.store(true, SeqCst);
    let (e, s, tx) = (engine.clone(), shared.clone(), tx.clone());
    // Si no se puede crear el hilo, `downloading` se queda puesto: no se insiste en bucle.
    let _ = std::thread::Builder::new().name("sillar-download".into()).spawn(move || {
        e.fetch_update(now(), true, &mut || publish(&e, &s));
        s.downloading.store(false, SeqCst);
        let _ = tx.send(Message::Wake);
    });
}

/// Lo fingido: lineas `disponible <version>`, `urgente <version>`, `atrasado`, `aviso` y
/// `web <direccion>` y
/// `bajando|lista|medida|sinespacio|fallida <version>` en `actualizaciones.prueba` del perfil.
#[cfg(feature = "pruebas")]
fn preview(profile: &std::path::Path) -> Option<View> {
    let text = std::fs::read_to_string(profile.join("actualizaciones.prueba")).ok()?;
    let mut view = View { status: Status::UpToDate, can_check: true, enabled: true, ..View::default() };
    for line in text.lines() {
        match line.split_once(' ').unwrap_or((line, "")) {
            (kind @ ("disponible" | "urgente"), version) => {
                view.status = Status::Available { version: version.into(), urgent: kind == "urgente" };
            }
            (kind @ ("bajando" | "lista" | "medida" | "sinespacio" | "fallida"), version) => {
                let stage = match kind {
                    "bajando" => Stage::Downloading(42),
                    "lista" => Stage::Ready,
                    "medida" => Stage::Metered,
                    "sinespacio" => Stage::NoSpace,
                    _ => Stage::Failed,
                };
                view.status = Status::Download { version: version.into(), urgent: false, stage };
            }
            ("atrasado", _) => view.status = Status::Stale,
            ("aviso", _) => view.notice = true,
            ("web", url) => view.web = url.into(),
            _ => {}
        }
    }
    Some(view)
}
