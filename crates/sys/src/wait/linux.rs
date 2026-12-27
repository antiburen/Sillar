//! La espera precisa en Linux: un evento sobre `Condvar`, cuyo plazo ya es de alta resolucion
//! (un futex con reloj monotono). No hace falta un temporizador aparte: basta el plazo.

use super::Woke;
use std::cell::Cell;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Evento de reinicio automatico.
#[derive(Default)]
pub(super) struct Event {
    set: Mutex<bool>,
    changed: Condvar,
}

impl Event {
    pub(super) fn new() -> Option<Event> {
        Some(Event::default())
    }

    pub(super) fn set(&self) {
        *self.set.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.changed.notify_one();
    }
}

/// El instante en que vence la espera armada.
pub(super) struct Timer(Cell<Instant>);

impl Timer {
    pub(super) fn new() -> Option<Timer> {
        Some(Timer(Cell::new(Instant::now())))
    }
}

/// Deja el plazo en dentro de `left`.
pub(super) fn arm(timer: &Timer, left: Duration) -> bool {
    Instant::now().checked_add(left).map(|at| timer.0.set(at)).is_some()
}

/// Duerme hasta el evento o el plazo.
pub(super) fn sleep(event: &Event, timer: &Timer) -> Woke {
    let left = timer.0.get().saturating_duration_since(Instant::now());
    let set = event.set.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut set, _) = event.changed.wait_timeout_while(set, left, |set| !*set).unwrap_or_else(PoisonError::into_inner);
    if std::mem::take(&mut *set) { Woke::Event } else { Woke::Timer }
}
