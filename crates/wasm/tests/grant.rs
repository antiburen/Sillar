//! El permiso por encima de la memoria libre: cuando se pide, que pasa sin el y cuando se devuelve.
#![forbid(unsafe_code)]

use rsm_shmem::Budget;
use rsm_wasm::{MemoryBudget, MemoryGrantor, Store};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const PAGE: u64 = 65536;

/// Concede hasta `limit` paginas y apunta lo que le piden, en paginas.
#[derive(Clone, Default)]
struct Fake {
    limit: Arc<AtomicU64>,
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
    fn lower(&self, total: u64) {
        self.calls.lock().unwrap().push(format!("lower {}", total / PAGE));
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
    s.alloc_table(rsm_wasm::types::RefType::FUNCREF, 100, None, false, rsm_wasm::Val::FuncRef(None)).unwrap();
    assert_eq!(fake.take(), Vec::<String>::new(), "lo libre no se pide");
    let m = s.alloc_memory(4, None, false, false).unwrap();
    assert_eq!(fake.take(), ["raise 8 si"]);
    // Al crecer con copia se pide tambien lo viejo, y lo que sobra de eso se devuelve.
    assert_eq!(s.memory_grow(m, 5), Some(4));
    assert_eq!(fake.take(), ["raise 12 si", "raise 16 si"]);
    assert_eq!(s.memory_grow(m, 1), Some(9));
    assert_eq!(fake.take(), ["raise 24 si", "lower 20"]);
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
    // Dentro de lo concedido no se pide nada mas que el pico, y sin el la copia se intenta igual.
    fake.take();
    assert_eq!(s.memory_grow(m, 2), Some(6));
    assert_eq!(fake.take(), ["raise 16 no"]);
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
