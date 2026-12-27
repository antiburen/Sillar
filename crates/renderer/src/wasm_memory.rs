//! La memoria de WebAssembly por encima de la libre se pide al navegador. La respuesta la entrega el hilo
//! que lee del canal ([`Replies::deliver`]), asi que quien espera no depende del principal: puede ser un
//! worker con el principal parado.

use crate::fonts::FontReplies;
use sillar_protocol::{ToBrowser, WASM_FREE_BYTES, WASM_MEMORY_BURST, WASM_MEMORY_PER_SECOND, WASM_STEP_BYTES};
use sillar_sys::ipc::Channel;
use sillar_webapi::MemoryGrantor;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Sin respuesta en este tiempo, es un «no».
pub const PATIENCE: Duration = Duration::from_secs(10);

// El renderer se limita a menos de lo que admite el navegador, para que uno honrado no llegue nunca a la
// inundacion, haga lo que haga la pagina. En `t` segundos cualesquiera manda como mucho:
// - devoluciones y las subidas que las recuperan: `GIVE_BACK_BURST + GIVE_BACK_PER_SECOND * t`, porque
//   cada devolucion paga por adelantado una subida por cada escalon que baja;
// - subidas hasta un nivel que no habia tenido: una por escalon, 16 hasta el tope de 4 GiB;
// - negativas (o sin respuesta, que son dos mensajes): `REFUSED_BURST + 1 + REFUSED_PER_SECOND * t`.
// Suman 57 de golpe y 6 por segundo, frente a 64 y 8.
const GIVE_BACK_BURST: u32 = WASM_MEMORY_BURST / 2;
const GIVE_BACK_PER_SECOND: u32 = WASM_MEMORY_PER_SECOND / 2;
const REFUSED_BURST: u32 = WASM_MEMORY_BURST / 8;
const REFUSED_PER_SECOND: u32 = WASM_MEMORY_PER_SECOND / 4;

/// Lo que el hilo que lee del canal entrega a quien espera una respuesta del navegador.
#[derive(Clone, Default)]
pub struct Waiting {
    pub fonts: Arc<FontReplies>,
    pub memory: Arc<Replies>,
    /// Y lo que no puede esperar a que el hilo principal mire.
    pub(crate) abandoned: Arc<crate::abandon::Abandoned>,
}

/// Desde ahora, la memoria de WebAssembly del proceso por encima de la libre se pide por `chan`.
pub fn install(chan: Arc<Channel>, replies: Arc<Replies>) {
    let grantor = BrowserGrantor::new(chan, replies, PATIENCE);
    sillar_webapi::set_wasm_memory_grantor(Box::new(grantor), WASM_FREE_BYTES, WASM_STEP_BYTES);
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
    clock: Box<dyn Fn() -> Instant + Send + Sync>,
    /// Lo que el navegador tiene concedido.
    held: Mutex<u64>,
    give_back: Mutex<Allowance>,
    refused: Mutex<Allowance>,
}

/// Un cupo de mensajes: `burst` de golpe y `per_second` sostenidos.
struct Allowance {
    left: f64,
    updated: Instant,
    burst: u32,
    per_second: u32,
}

impl Allowance {
    fn new(now: Instant, burst: u32, per_second: u32) -> Allowance {
        Allowance { left: burst.into(), updated: now, burst, per_second }
    }

    /// Si quedan `n`, contado lo repuesto hasta `now`.
    fn has(&mut self, now: Instant, n: u64) -> bool {
        let elapsed = now.saturating_duration_since(self.updated).as_secs_f64();
        self.updated = self.updated.max(now);
        self.left = (self.left + elapsed * f64::from(self.per_second)).min(f64::from(self.burst));
        self.left >= n as f64
    }

    fn spend(&mut self, n: u64) {
        self.left -= n as f64;
    }
}

impl BrowserGrantor {
    pub fn new(chan: Arc<Channel>, replies: Arc<Replies>, patience: Duration) -> BrowserGrantor {
        BrowserGrantor::with_clock(chan, replies, patience, Box::new(Instant::now))
    }

    fn with_clock(chan: Arc<Channel>, replies: Arc<Replies>, patience: Duration, clock: Box<dyn Fn() -> Instant + Send + Sync>) -> BrowserGrantor {
        let give_back = Mutex::new(Allowance::new(clock(), GIVE_BACK_BURST, GIVE_BACK_PER_SECOND));
        let refused = Mutex::new(Allowance::new(clock(), REFUSED_BURST, REFUSED_PER_SECOND));
        BrowserGrantor { chan, replies, patience, clock, held: Mutex::new(WASM_FREE_BYTES), give_back, refused }
    }

    fn held(&self) -> MutexGuard<'_, u64> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, id: u32, total: u64) -> bool {
        self.chan.send(&ToBrowser::WasmMemory { id, total }.encode()).is_ok()
    }
}

fn lock(a: &Mutex<Allowance>) -> MutexGuard<'_, Allowance> {
    a.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MemoryGrantor for BrowserGrantor {
    fn raise(&self, total: u64) -> bool {
        // Sin cupo para otra negativa, es que no sin preguntar.
        if !lock(&self.refused).has((self.clock)(), 1) {
            return false;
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
            Some(false) => lock(&self.refused).spend(1),
            // Puede haberse concedido y llegar tarde: se deja como estaba (los mensajes van en orden).
            None => {
                self.send(0, *held);
                lock(&self.refused).spend(2);
            }
        }
        reply == Some(true)
    }

    fn lower(&self, total: u64) -> bool {
        let mut held = self.held();
        // El mensaje y, por adelantado, una subida por cada escalon que habria que recuperar.
        let cost = (1 + held.saturating_sub(total).div_ceil(WASM_STEP_BYTES)).min(GIVE_BACK_BURST.into());
        let mut allowance = lock(&self.give_back);
        if !allowance.has((self.clock)(), cost) {
            return false;
        }
        allowance.spend(cost);
        *held = total;
        self.send(0, total);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_webapi::MemoryBudget;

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
        assert!(g.lower(WASM_FREE_BYTES));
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

    /// Un reloj que solo avanza cuando se le dice, para que lo repuesto no dependa de la maquina.
    fn stopped_clock() -> (Arc<Mutex<Instant>>, Box<dyn Fn() -> Instant + Send + Sync>) {
        let now = Arc::new(Mutex::new(Instant::now()));
        let read = now.clone();
        (now, Box::new(move || *read.lock().unwrap()))
    }

    /// Un navegador que contesta a todo con `granted` y apunta lo que le llega, hasta que se cierra el canal.
    fn browser(theirs: Channel, replies: Arc<Replies>, granted: bool) -> std::thread::JoinHandle<Vec<(u32, u64)>> {
        std::thread::spawn(move || {
            let mut got = Vec::new();
            while let Ok(m) = theirs.recv() {
                let ToBrowser::WasmMemory { id, total } = ToBrowser::decode(&m).unwrap() else { panic!("otro mensaje") };
                got.push((id, total));
                if id != 0 {
                    replies.deliver(id, granted);
                }
            }
            got
        })
    }

    #[test]
    fn a_loop_of_refused_grows_stays_within_the_allowance() {
        let (ours, theirs) = Channel::pair().unwrap();
        let replies = Arc::new(Replies::default());
        let (now, clock) = stopped_clock();
        let g = BrowserGrantor::with_clock(Arc::new(ours), replies.clone(), Duration::from_secs(600), clock);
        let browser = browser(theirs, replies, false);
        for _ in 0..100_000 {
            assert!(!g.raise(2 * WASM_FREE_BYTES));
        }
        // Pasado un rato se vuelve a preguntar, por si ya hay sitio.
        *now.lock().unwrap() += Duration::from_secs(1);
        for _ in 0..100_000 {
            assert!(!g.raise(2 * WASM_FREE_BYTES));
        }
        drop(g);
        assert_eq!(browser.join().unwrap().len(), (REFUSED_BURST + REFUSED_PER_SECOND) as usize);
    }

    /// Cada vuelta pide una subida y ofrece una devolucion: sin cuenta propia, el navegador lo tomaria por
    /// una inundacion. Sin cupo se queda con lo concedido, y lo devuelve la recogida en reposo.
    #[test]
    fn ten_thousand_memories_made_and_dropped_stay_within_the_quota() {
        const GIB: u64 = 1 << 30;
        let (ours, theirs) = Channel::pair().unwrap();
        let replies = Arc::new(Replies::default());
        let (now, clock) = stopped_clock();
        let g = BrowserGrantor::with_clock(Arc::new(ours), replies.clone(), Duration::from_secs(600), clock);
        let browser = browser(theirs, replies, true);
        let budget = MemoryBudget::new(4 * GIB);
        budget.set_grantor(Box::new(g), WASM_FREE_BYTES, WASM_STEP_BYTES);
        for _ in 0..10_000 {
            assert!(budget.try_charge(GIB));
            budget.release(GIB);
        }
        // La recogida en reposo, un rato despues.
        *now.lock().unwrap() += Duration::from_secs(1);
        budget.settle();
        drop(budget);
        let got = browser.join().unwrap();
        // Con el reloj parado, todo llega de golpe: lo mas exigente para el cupo.
        assert!(got.len() < WASM_MEMORY_BURST as usize, "{}", got.len());
        let [.., (asked, high), (0, low)] = got[..] else { panic!("{got:?}") };
        assert!(asked != 0 && high == GIB, "se habia quedado con lo concedido: {got:?}");
        assert_eq!(low, WASM_FREE_BYTES);
    }
}
