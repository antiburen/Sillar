//! Entrada del usuario que el renderer ya tiene y aun no ha atendido
//! (`navigator.scheduling.isInputPending`). La cuenta el hilo que lee del navegador al llegar
//! (sube) y el principal al atenderla (baja); con la cola vacia se pone a cero.

use std::sync::atomic::{AtomicU32, Ordering};

/// Discreta (teclas, botones, texto) y continua (movimientos y rueda).
static PENDING: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

pub fn arrived(continuous: bool) {
    PENDING[usize::from(continuous)].fetch_add(1, Ordering::Relaxed);
}

pub fn handled(continuous: bool) {
    let _ = PENDING[usize::from(continuous)].try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
}

pub fn clear() {
    for n in &PENDING {
        n.store(0, Ordering::Relaxed);
    }
}

pub fn pending(include_continuous: bool) -> bool {
    PENDING[0].load(Ordering::Relaxed) > 0 || include_continuous && PENDING[1].load(Ordering::Relaxed) > 0
}
