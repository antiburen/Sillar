//! La memoria de WebAssembly por encima de la libre se pide al navegador. La respuesta la entrega el hilo
//! que lee del canal ([`Replies::deliver`]), asi que quien espera no depende del principal: puede ser un
//! worker con el principal parado.

use crate::fonts::FontReplies;
use rsm_protocol::{ToBrowser, WASM_FREE_BYTES, WASM_STEP_BYTES};
use rsm_sys::ipc::Channel;
use rsm_webapi::MemoryGrantor;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Sin respuesta en este tiempo, es un «no».
pub const PATIENCE: Duration = Duration::from_secs(10);

/// Lo que el hilo que lee del canal entrega a quien espera una respuesta del navegador.
#[derive(Clone, Default)]
pub struct Waiting {
    pub fonts: Arc<FontReplies>,
    pub memory: Arc<Replies>,
}

/// Desde ahora, la memoria de WebAssembly del proceso por encima de la libre se pide por `chan`.
pub fn install(chan: Arc<Channel>, replies: Arc<Replies>) {
    let grantor = BrowserGrantor::new(chan, replies, PATIENCE);
    rsm_webapi::set_wasm_memory_grantor(Box::new(grantor), WASM_FREE_BYTES, WASM_STEP_BYTES);
}

/// Las peticiones que esperan respuesta.
#[derive(Default)]
pub struct Replies {
    state: Mutex<State>,
    ready: Condvar,
}

#[derive(Default)]
struct State {
    next: u32,
    waiting: HashMap<u32, Option<bool>>,
    closed: bool,
}

impl Replies {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// La respuesta a la peticion `id` (si ya nadie la espera, se ignora).
    pub fn deliver(&self, id: u32, granted: bool) {
        if let Some(slot) = self.state().waiting.get_mut(&id) {
            *slot = Some(granted);
            self.ready.notify_all();
        }
    }

    /// El canal se corto: no habra mas respuestas.
    pub fn close(&self) {
        self.state().closed = true;
        self.ready.notify_all();
    }

    /// Apunta una peticion nueva; su identificador, nunca cero.
    fn open(&self) -> Option<u32> {
        let mut s = self.state();
        if s.closed {
            return None;
        }
        s.next = s.next.checked_add(1).unwrap_or(1);
        let id = s.next;
        s.waiting.insert(id, None);
        Some(id)
    }

    fn forget(&self, id: u32) {
        self.state().waiting.remove(&id);
    }

    /// La respuesta a `id`, o `None` si no llega en `patience` o se corta el canal.
    fn wait(&self, id: u32, patience: Duration) -> Option<bool> {
        let end = Instant::now() + patience;
        let mut s = self.state();
        loop {
            if let Some(Some(granted)) = s.waiting.get(&id) {
                let granted = *granted;
                s.waiting.remove(&id);
                return Some(granted);
            }
            let left = end.saturating_duration_since(Instant::now());
            if s.closed || left.is_zero() {
                s.waiting.remove(&id);
                return None;
            }
            s = self.ready.wait_timeout(s, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

/// Pide al navegador. Sus llamadas no se solapan: el presupuesto las hace de una en una.
pub struct BrowserGrantor {
    chan: Arc<Channel>,
    replies: Arc<Replies>,
    patience: Duration,
    /// Lo que el navegador tiene concedido.
    held: Mutex<u64>,
    refused: Mutex<Refused>,
}

/// Tras un «no», las siguientes peticiones de tanto o mas se contestan aqui, sin preguntar: una, luego
/// dos, cuatro... Asi un bucle de `grow` rechazados no gasta el cupo de peticiones del navegador (que lo
/// tomaria por una inundacion) y el renderer acaba enterandose si vuelve a haber sitio.
#[derive(Default)]
struct Refused {
    total: u64,
    skip: u32,
    left: u32,
}

impl BrowserGrantor {
    pub fn new(chan: Arc<Channel>, replies: Arc<Replies>, patience: Duration) -> BrowserGrantor {
        BrowserGrantor { chan, replies, patience, held: Mutex::new(WASM_FREE_BYTES), refused: Mutex::default() }
    }

    fn refused(&self) -> MutexGuard<'_, Refused> {
        self.refused.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn held(&self) -> MutexGuard<'_, u64> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, id: u32, total: u64) -> bool {
        self.chan.send(&ToBrowser::WasmMemory { id, total }.encode()).is_ok()
    }
}

impl MemoryGrantor for BrowserGrantor {
    fn raise(&self, total: u64) -> bool {
        {
            let mut r = self.refused();
            if r.left > 0 && total >= r.total {
                r.left -= 1;
                return false;
            }
        }
        let Some(id) = self.replies.open() else { return false };
        if !self.send(id, total) {
            self.replies.forget(id);
            return false;
        }
        let reply = self.replies.wait(id, self.patience);
        let mut held = self.held();
        match reply {
            Some(true) => *held = total,
            Some(false) => {}
            // Puede haberse concedido y llegar tarde: se deja como estaba (los mensajes van en orden).
            None => {
                self.send(0, *held);
            }
        }
        let mut r = self.refused();
        if reply == Some(true) {
            *r = Refused::default();
        } else {
            let skip = r.skip.saturating_mul(2).max(1);
            *r = Refused { total, skip, left: skip };
        }
        reply == Some(true)
    }

    fn lower(&self, total: u64) {
        *self.held() = total;
        // Se ha soltado memoria: puede que ahora si.
        *self.refused() = Refused::default();
        self.send(0, total);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(c: &Channel) -> (u32, u64) {
        match ToBrowser::decode(&c.recv().unwrap()).unwrap() {
            ToBrowser::WasmMemory { id, total } => (id, total),
            m => panic!("{m:?}"),
        }
    }

    #[test]
    fn a_reply_answers_the_one_waiting() {
        let (ours, theirs) = Channel::pair().unwrap();
        let replies = Arc::new(Replies::default());
        let g = BrowserGrantor::new(Arc::new(ours), replies.clone(), Duration::from_secs(600));
        let browser = std::thread::spawn(move || {
            for granted in [true, false] {
                let (id, total) = read(&theirs);
                replies.deliver(id, granted);
                assert_eq!(total, if granted { 2 * WASM_FREE_BYTES } else { 3 * WASM_FREE_BYTES });
            }
            theirs
        });
        assert!(g.raise(2 * WASM_FREE_BYTES));
        assert!(!g.raise(3 * WASM_FREE_BYTES));
        let theirs = browser.join().unwrap();
        g.lower(WASM_FREE_BYTES);
        assert_eq!(read(&theirs), (0, WASM_FREE_BYTES));
    }

    #[test]
    fn no_reply_is_a_no_and_what_was_asked_is_taken_back() {
        let (ours, theirs) = Channel::pair().unwrap();
        let replies = Arc::new(Replies::default());
        let g = BrowserGrantor::new(Arc::new(ours), replies.clone(), Duration::from_millis(1));
        assert!(!g.raise(2 * WASM_FREE_BYTES));
        assert_eq!(read(&theirs).1, 2 * WASM_FREE_BYTES);
        assert_eq!(read(&theirs), (0, WASM_FREE_BYTES));
        replies.close();
        assert!(!g.raise(2 * WASM_FREE_BYTES), "sin canal no se espera");
        assert!(!g.raise(2 * WASM_FREE_BYTES), "sin canal no se espera");
    }

    #[test]
    fn a_loop_of_refused_grows_asks_ever_more_rarely() {
        let (ours, theirs) = Channel::pair().unwrap();
        let replies = Arc::new(Replies::default());
        let g = BrowserGrantor::new(Arc::new(ours), replies.clone(), Duration::from_secs(600));
        // Dice que no a todo y cuenta lo que le preguntan, hasta que se le suelta algo.
        let browser = std::thread::spawn(move || {
            let mut asked = 0;
            loop {
                let (id, _) = read(&theirs);
                if id == 0 {
                    break (asked, theirs);
                }
                asked += 1;
                replies.deliver(id, false);
            }
        });
        for _ in 0..100_000 {
            assert!(!g.raise(2 * WASM_FREE_BYTES));
        }
        g.lower(WASM_FREE_BYTES);
        let (asked, _theirs) = browser.join().unwrap();
        assert!((10..=20).contains(&asked), "{asked}");
    }
}
