//! El permiso por encima de la memoria libre: cuando se pide, que pasa sin el y cuando se devuelve.
#![forbid(unsafe_code)]

use sillar_shmem::Budget;
use sillar_wasm::{MemoryBudget, MemoryGrantor, Store};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PAGE: u64 = 65536;

/// Concede hasta `limit` paginas y apunta lo que le piden, en paginas.
#[derive(Clone, Default)]
struct Fake {
    limit: Arc<AtomicU64>,
    /// Las devoluciones ahora no se pueden hacer.
    busy: Arc<AtomicBool>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }
}

impl MemoryGrantor for Fake {
    fn raise(&self, total: u64) -> bool {
        let ok = total <= self.limit.load(Ordering::Relaxed) * PAGE;
        self.calls.lock().unwrap().push(format!("raise {} {}", total / PAGE, if ok { "si" } else { "no" }));
        ok
    }
    fn lower(&self, total: u64) -> bool {
        let ok = !self.busy.load(Ordering::Relaxed);
        if ok {
            self.calls.lock().unwrap().push(format!("lower {}", total / PAGE));
        }
        ok
    }
}

/// 4 paginas libres, escalones de 4 y tope de 64.
fn setup(limit: u64) -> (Fake, Arc<MemoryBudget>, Store) {
    let fake = Fake::default();
    fake.limit.store(limit, Ordering::Relaxed);
    let budget = Arc::new(MemoryBudget::new(64 * PAGE));
    budget.set_grantor(Box::new(fake.clone()), 4 * PAGE, 4 * PAGE);
    let mut store = Store::new();
    store.set_memory_budget(budget.clone());
    (fake, budget, store)
}

#[test]
fn asks_only_above_the_free_part_and_in_whole_steps() {
    let (fake, budget, mut s) = setup(64);
    s.alloc_memory(2, None, false, false).unwrap();
    s.alloc_table(sillar_wasm::types::RefType::FUNCREF, 100, None, false, sillar_wasm::Val::FuncRef(None)).unwrap();
    assert_eq!(fake.take(), Vec::<String>::new(), "lo libre no se pide");
    let m = s.alloc_memory(4, None, false, false).unwrap();
    assert_eq!(fake.take(), ["raise 8 si"]);
    // La memoria crece en su sitio, sin copia: no se pide nada por la vieja.
    assert_eq!(s.memory_grow(m, 5), Some(4));
    assert_eq!(fake.take(), ["raise 12 si"]);
    assert_eq!(s.memory_grow(m, 1), Some(9));
    assert_eq!(fake.take(), ["raise 16 si"]);
    drop(s);
    assert_eq!(fake.take().last().map(String::as_str), Some("lower 4"));
    assert_eq!(budget.used(), 0);
}

#[test]
fn without_permission_nothing_grows_and_nothing_stays_charged() {
    let (fake, budget, mut s) = setup(8);
    let m = s.alloc_memory(6, None, false, false).unwrap();
    let used = budget.used();
    assert!(s.alloc_memory(3, None, false, false).is_err());
    assert_eq!(budget.used(), used);
    assert_eq!(fake.take(), ["raise 8 si", "raise 12 no"]);
    assert!(!s.memory_can_grow(m, 3));
    assert_eq!(s.memory_grow(m, 3), None);
    assert_eq!(s.memory_len(m), Some(6 * PAGE));
    assert_eq!(budget.used(), used);
    // Dentro de lo concedido no se pide nada.
    fake.take();
    assert_eq!(s.memory_grow(m, 2), Some(6));
    assert!(fake.take().is_empty());
}

/// Una tabla si se copia al crecer: se pide tambien lo viejo, lo que sobra se devuelve, y sin permiso
/// para ese pico la copia se intenta igual.
#[test]
fn a_table_that_grows_by_copying_asks_for_the_old_one_too() {
    const PER_PAGE: u64 = PAGE / 8;
    let funcref = sillar_wasm::types::RefType::FUNCREF;
    let null = || sillar_wasm::Val::FuncRef(None);
    let (fake, _budget, mut s) = setup(64);
    let t = s.alloc_table(funcref, 6 * PER_PAGE, None, false, null()).unwrap();
    assert_eq!(fake.take(), ["raise 8 si"]);
    assert_eq!(s.table_grow(t, 5 * PER_PAGE, null()), Some(6 * PER_PAGE));
    assert_eq!(fake.take(), ["raise 12 si", "raise 20 si", "lower 16"]);

    let (fake, _budget, mut s) = setup(12);
    let t = s.alloc_table(funcref, 6 * PER_PAGE, None, false, null()).unwrap();
    fake.take();
    assert_eq!(s.table_grow(t, 2 * PER_PAGE, null()), Some(6 * PER_PAGE));
    assert_eq!(fake.take(), ["raise 16 no"]);
    assert_eq!(s.table_size(t), Some(8 * PER_PAGE));
}

#[test]
fn shared_memories_ask_as_they_grow_and_what_is_outside_never_asks() {
    let (fake, budget, mut s) = setup(16);
    assert!(budget.try_charge_outside(20 * PAGE));
    assert!(fake.take().is_empty());
    let m = s.alloc_memory(3, Some(32), false, true).unwrap();
    assert!(fake.take().is_empty(), "lo de fuera tampoco cuenta despues");
    assert_eq!(s.memory_grow(m, 4), Some(3));
    assert_eq!(fake.take(), ["raise 8 si"]);
    assert_eq!(s.memory_grow(m, 20), None);
    assert_eq!(s.memory_len(m), Some(7 * PAGE));
    budget.release_outside(20 * PAGE);
    drop(s);
    assert_eq!(budget.used(), 0);
}

#[test]
fn the_margin_keeps_a_small_drop_from_giving_back() {
    let (fake, budget, _s) = setup(64);
    assert!(budget.try_charge(10 * PAGE));
    assert_eq!(fake.take(), ["raise 12 si"]);
    Budget::release(&*budget, 3 * PAGE);
    assert!(budget.try_charge(3 * PAGE));
    assert!(fake.take().is_empty());
    budget.release(8 * PAGE);
    assert_eq!(fake.take(), ["lower 8"]);
    assert!(!budget.try_charge(63 * PAGE), "el tope manda antes que el permiso");
    assert!(fake.take().is_empty());
}

#[test]
fn what_cannot_be_given_back_now_stays_granted_and_is_offered_again() {
    let (fake, budget, _s) = setup(64);
    assert!(budget.try_charge(10 * PAGE));
    assert_eq!(fake.take(), ["raise 12 si"]);
    fake.busy.store(true, Ordering::Relaxed);
    budget.release(10 * PAGE);
    // Sigue concedido: volver a usarlo no pide nada.
    assert!(budget.try_charge(10 * PAGE));
    budget.release(10 * PAGE);
    assert!(fake.take().is_empty());
    fake.busy.store(false, Ordering::Relaxed);
    budget.settle();
    assert_eq!(fake.take(), ["lower 4"]);
}

/// Concede lo que se le diga por `reply`, cuando se le diga; `asked` avisa de que le han preguntado.
struct Slow {
    asked: Sender<()>,
    reply: Mutex<Receiver<bool>>,
    lowered: Arc<Mutex<Vec<u64>>>,
}

impl MemoryGrantor for Slow {
    fn raise(&self, _: u64) -> bool {
        self.asked.send(()).unwrap();
        self.reply.lock().unwrap().recv().unwrap_or(false)
    }
    fn lower(&self, total: u64) -> bool {
        self.lowered.lock().unwrap().push(total / PAGE);
        true
    }
}

#[test]
fn releasing_never_waits_for_a_reply() {
    let ((asked_tx, asked), (reply, reply_rx)) = (channel(), channel());
    let lowered = Arc::new(Mutex::new(Vec::new()));
    let budget = Arc::new(MemoryBudget::new(64 * PAGE));
    budget.set_grantor(Box::new(Slow { asked: asked_tx, reply: Mutex::new(reply_rx), lowered: lowered.clone() }), 4 * PAGE, 4 * PAGE);
    assert!(budget.try_charge(2 * PAGE));
    let b = budget.clone();
    let asker = std::thread::spawn(move || b.try_charge(4 * PAGE));
    asked.recv().unwrap();
    // Sin respuesta aun: soltar, cobrar lo que ya esta concedido y lo que no pide permiso no esperan.
    let (done, finished) = channel();
    let b = budget.clone();
    std::thread::spawn(move || {
        b.release(PAGE);
        assert!(b.try_charge(PAGE));
        assert!(b.try_charge_outside(PAGE));
        b.release_outside(PAGE);
        assert!(b.can_charge(PAGE));
        b.release(2 * PAGE);
        done.send(()).unwrap();
    });
    // El plazo solo corta un cuelgue.
    finished.recv_timeout(Duration::from_secs(60)).expect("ha esperado a la respuesta");
    assert!(lowered.lock().unwrap().is_empty(), "con una peticion en curso no se devuelve");
    reply.send(true).unwrap();
    assert!(asker.join().unwrap());
    assert_eq!(budget.used(), 4 * PAGE);
}

/// Lo que gasta del cupo de peticiones del navegador una pagina legitima: de 64 en 64 KiB hasta 4 GiB
/// y soltandolo todo, una vez por escalon de 256 MiB.
#[test]
fn a_page_at_a_time_to_4_gib_and_back_asks_once_per_step() {
    const STEP: u64 = 256 << 20;
    let fake = Fake::default();
    fake.limit.store(u64::MAX / PAGE, Ordering::Relaxed);
    let budget = MemoryBudget::new(4 << 30);
    budget.set_grantor(Box::new(fake.clone()), STEP, STEP);
    for _ in 0..(4u64 << 30) / PAGE {
        assert!(budget.try_charge(PAGE));
    }
    let raises = fake.take().len();
    for _ in 0..(4u64 << 30) / PAGE {
        budget.release(PAGE);
    }
    let lowers = fake.take().len();
    assert_eq!(raises, 15);
    assert!(lowers <= 15, "{lowers}");
}
