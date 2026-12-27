//! La espera precisa en Windows: un evento y un temporizador de alta resolucion
//! (`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`).

use super::Woke;
use crate::w32::{self, k32};
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::time::Duration;

/// Evento de reinicio automatico.
pub(super) struct Event(OwnedHandle);

impl Event {
    pub(super) fn new() -> Option<Event> {
        // SAFETY: punteros nulos permitidos (sin atributos ni nombre); reinicio automatico.
        let h = unsafe { k32::CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        w32::owned_or_null(h).ok().map(Event)
    }

    pub(super) fn set(&self) {
        // SAFETY: handle de evento valido mientras viva `self`.
        unsafe { k32::SetEvent(self.0.as_raw_handle()) };
    }
}

pub(super) struct Timer(OwnedHandle);

impl Timer {
    pub(super) fn new() -> Option<Timer> {
        let access = k32::SYNCHRONIZE | k32::TIMER_MODIFY_STATE;
        // SAFETY: punteros nulos permitidos (sin atributos ni nombre).
        let h = unsafe { k32::CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), k32::CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, access) };
        w32::owned_or_null(h).ok().map(Timer)
    }
}

/// Deja el temporizador armado para dentro de `left`.
pub(super) fn arm(timer: &Timer, left: Duration) -> bool {
    // Negativo: relativo, en unidades de 100 ns. Hacia arriba, para no despertar antes del
    // plazo y volver a esperar lo que falte.
    let due = -(left.as_nanos().div_ceil(100).min(i64::MAX as u128) as i64);
    // SAFETY: temporizador valido; `due` vive durante la llamada; sin rutina de aviso.
    // Armarlo lo deja sin senalar aunque hubiera vencido en una espera anterior.
    unsafe { k32::SetWaitableTimer(timer.0.as_raw_handle(), &due, 0, std::ptr::null(), std::ptr::null(), 0) != 0 }
}

/// Duerme hasta el evento o el temporizador.
pub(super) fn sleep(event: &Event, timer: &Timer) -> Woke {
    let handles = [event.0.as_raw_handle(), timer.0.as_raw_handle()];
    // SAFETY: dos handles validos, vivos mientras vivan sus duenos.
    let woken = unsafe { k32::WaitForMultipleObjects(2, handles.as_ptr(), 0, k32::INFINITE) };
    if woken == k32::WAIT_OBJECT_0 + 1 {
        return Woke::Timer;
    }
    // La espera acabo antes que el temporizador: no se deja armado.
    // SAFETY: temporizador valido.
    unsafe { k32::CancelWaitableTimer(timer.0.as_raw_handle()) };
    if woken == k32::WAIT_OBJECT_0 { Woke::Event } else { Woke::Failed }
}
