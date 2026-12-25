//! Trabajos que un documento manda a otros hilos y recoge en el orden en que los pidio.
//!
//! Cada documento tiene pocos en los hilos a la vez y los demas esperan aqui, asi que no
//! acapara los hilos que decodifican para todos. Lo que espera tiene tope de trabajos y de
//! bytes, y se suelta con el documento: al descartarlo, lo que aun no ha empezado no se hace.

use crate::{Spawn, Waker};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

/// Trabajos de un documento encargados y sin entregar: acota los hilos que ocupa y los
/// resultados que se guardan mientras esperan su turno.
const IN_FLIGHT: usize = 2;
/// Trabajos pendientes por documento.
const MAX_PENDING: usize = 1024;
/// Bytes que pueden retener los trabajos pendientes de un documento.
const MAX_BYTES: usize = 128 << 20;

type Job<R> = Box<dyn FnOnce() -> R + Send>;

struct Task<K, R> {
    id: u64,
    key: K,
    bytes: usize,
    /// Sin encargar todavia.
    job: Option<Job<R>>,
    result: Option<R>,
}

pub struct Offload<K, R> {
    spawn: Spawn,
    waker: Waker,
    alive: Arc<AtomicBool>,
    tx: Sender<(u64, R)>,
    rx: Receiver<(u64, R)>,
    /// En el orden en que se pidieron: los encargados van delante de los que esperan.
    tasks: VecDeque<Task<K, R>>,
    next: u64,
    bytes: usize,
}

impl<K, R> Drop for Offload<K, R> {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
    }
}

impl<K, R: Send + 'static> Offload<K, R> {
    pub fn new(waker: Waker, spawn: Spawn) -> Offload<K, R> {
        let (tx, rx) = channel();
        Offload { spawn, waker, alive: Arc::new(AtomicBool::new(true)), tx, rx, tasks: VecDeque::new(), next: 0, bytes: 0 }
    }

    /// Cabe otro trabajo que retiene `bytes`.
    pub fn room(&self, bytes: usize) -> bool {
        self.tasks.len() < MAX_PENDING && self.bytes.saturating_add(bytes) <= MAX_BYTES
    }

    /// Apunta un trabajo (quien llama mira antes [`Offload::room`]).
    pub fn push(&mut self, key: K, bytes: usize, job: impl FnOnce() -> R + Send + 'static) {
        self.next += 1;
        self.bytes = self.bytes.saturating_add(bytes);
        self.tasks.push_back(Task { id: self.next, key, bytes, job: Some(Box::new(job)), result: None });
        self.submit();
    }

    fn submit(&mut self) {
        for task in self.tasks.iter_mut().take(IN_FLIGHT) {
            let Some(job) = task.job.take() else { continue };
            let (id, tx, waker, alive) = (task.id, self.tx.clone(), self.waker.clone(), self.alive.clone());
            (self.spawn)(Box::new(move || {
                if alive.load(Ordering::Relaxed) && tx.send((id, job())).is_ok() {
                    waker();
                }
            }));
        }
    }

    /// Suelta los que aun no se han encargado y cumplen `gone`.
    pub fn cancel(&mut self, gone: impl Fn(&K) -> bool) {
        let mut freed = 0;
        self.tasks.retain(|t| {
            let drop = t.job.is_some() && gone(&t.key);
            freed += if drop { t.bytes } else { 0 };
            !drop
        });
        self.bytes -= freed;
    }

    /// Los terminados que no esperan a ninguno pedido antes.
    pub fn poll(&mut self) -> Vec<(K, R)> {
        while let Ok((id, result)) = self.rx.try_recv() {
            if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) {
                t.result = Some(result);
            }
        }
        let mut done = Vec::new();
        while self.tasks.front().is_some_and(|t| t.result.is_some()) {
            if let Some(Task { key, bytes, result: Some(r), .. }) = self.tasks.pop_front() {
                self.bytes -= bytes;
                done.push((key, r));
            }
        }
        self.submit();
        done
    }

    /// Queda alguno sin entregar.
    pub fn pending(&self) -> bool {
        !self.tasks.is_empty()
    }

    /// Queda alguno sin entregar cuya clave cumple `f`.
    pub fn waits(&self, f: impl Fn(&K) -> bool) -> bool {
        self.tasks.iter().any(|t| f(&t.key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        /// Lo encargado a los "otros hilos": la prueba decide cuando y en que orden corre.
        static SENT: RefCell<Vec<Box<dyn FnOnce() + Send>>> = const { RefCell::new(Vec::new()) };
    }

    fn spawn(job: Box<dyn FnOnce() + Send>) {
        SENT.with(|s| s.borrow_mut().push(job));
    }

    fn store() -> Offload<u32, u32> {
        SENT.with(|s| s.borrow_mut().clear());
        Offload::new(Arc::new(|| {}), spawn)
    }

    fn sent() -> usize {
        SENT.with(|s| s.borrow().len())
    }

    /// Corre el ultimo encargado.
    fn run_last() {
        let job = SENT.with(|s| s.borrow_mut().pop());
        job.expect("hay un encargo")();
    }

    #[test]
    fn results_come_in_the_order_asked_however_they_finish() {
        let mut o = store();
        for n in 0..3 {
            o.push(n, 10, move || n * 100);
        }
        assert_eq!(sent(), IN_FLIGHT);
        // Acaba antes el segundo: nada que entregar, y el tercero espera (no se amontonan
        // resultados detras de uno lento).
        run_last();
        assert_eq!(o.poll(), []);
        assert_eq!(sent(), 1);
        run_last();
        assert_eq!(o.poll(), [(0, 0), (1, 100)]);
        run_last();
        assert_eq!(o.poll(), [(2, 200)]);
        assert!(!o.pending());
        assert_eq!(o.bytes, 0);
    }

    #[test]
    fn what_is_waiting_is_dropped_when_cancelled_or_with_the_document() {
        let mut o = store();
        for n in 0..5 {
            o.push(n, 1, move || n);
        }
        o.cancel(|k| *k >= 3);
        assert_eq!(o.bytes, 3);
        assert!(o.waits(|k| *k == 2) && !o.waits(|k| *k == 3));
        // Lo ya encargado no se cancela.
        o.cancel(|_| true);
        assert!(o.waits(|k| *k == 0) && !o.waits(|k| *k == 2));
        let jobs = SENT.with(|s| std::mem::take(&mut *s.borrow_mut()));
        let ran = Arc::new(AtomicBool::new(false));
        let witness = ran.clone();
        o.push(9, 1, move || {
            witness.store(true, Ordering::Relaxed);
            9
        });
        drop(o);
        jobs.into_iter().for_each(|j| j());
        assert_eq!(sent(), 0);
        assert!(!ran.load(Ordering::Relaxed));
    }

    #[test]
    fn a_document_has_a_limit_of_pending_jobs_and_bytes() {
        let mut o = store();
        assert!(o.room(MAX_BYTES) && !o.room(MAX_BYTES + 1));
        o.push(0, MAX_BYTES - 1, || 0);
        assert!(o.room(1) && !o.room(2));
        for n in 1..MAX_PENDING as u32 {
            o.push(n, 0, move || n);
        }
        assert!(!o.room(0));
        assert_eq!(sent(), IN_FLIGHT);
    }
}
