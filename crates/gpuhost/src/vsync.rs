//! Ritmo de los fotogramas: avisa a quien lo pidio tras el siguiente refresco del monitor (los
//! renderers, y el navegador para sus lienzos en la GPU). Sin peticiones, el hilo duerme.

use sillar_protocol::{PageId, ToRenderer};
use sillar_sys::ipc::AsyncChannel;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Si la espera vuelve antes que esto, no ha esperado a ningun refresco (escritorio remoto,
/// pantalla apagada): el ritmo se marca con el reloj.
const TOO_SOON: Duration = Duration::from_millis(2);
const FALLBACK: Duration = Duration::from_millis(16);

enum Request {
    Renderer(Arc<AsyncChannel>, PageId),
    Then(Box<dyn FnOnce() + Send>),
}

pub struct Vsync(Option<Sender<Request>>);

impl Default for Vsync {
    fn default() -> Vsync {
        Vsync::new()
    }
}

impl Vsync {
    pub fn new() -> Vsync {
        let (tx, rx) = channel();
        let ok = std::thread::Builder::new().name("sillar-vsync".into()).spawn(move || run(&rx)).is_ok();
        Vsync(ok.then_some(tx))
    }

    pub fn request(&self, chan: Arc<AsyncChannel>, page: PageId) {
        if let Some(tx) = &self.0 {
            let _ = tx.send(Request::Renderer(chan, page));
        }
    }

    /// Llama a `then` desde el hilo del ritmo tras el siguiente refresco. Falso si no hay hilo.
    pub fn after_refresh(&self, then: impl FnOnce() + Send + 'static) -> bool {
        self.0.as_ref().is_some_and(|tx| tx.send(Request::Then(Box::new(then))).is_ok())
    }
}

fn run(rx: &Receiver<Request>) {
    let mut last = Instant::now();
    while let Ok(first) = rx.recv() {
        let start = Instant::now();
        let waited = sillar_sys::window::wait_for_vblank().is_ok();
        if !waited || (start.elapsed() < TOO_SOON && last.elapsed() < FALLBACK / 2) {
            std::thread::sleep(FALLBACK.saturating_sub(last.elapsed()));
        }
        last = Instant::now();
        let mut done: Vec<Request> = vec![first];
        done.extend(rx.try_iter());
        for r in done {
            match r {
                Request::Renderer(chan, page) => drop(chan.send(ToRenderer::FrameTick { page }.encode())),
                Request::Then(then) => then(),
            }
        }
    }
}
