//! `Region` en Windows: `VirtualAlloc` y `VirtualFree`.

use crate::w32::k32;
use std::ptr::NonNull;

/// Reserva `n` bytes de direcciones, sin memoria.
pub(super) fn reserve(n: usize) -> Option<NonNull<u8>> {
    // SAFETY: sin direccion fija no toca nada de lo que ya hay.
    let p = unsafe { k32::VirtualAlloc(std::ptr::null(), n, k32::MEM_RESERVE, k32::PAGE_NOACCESS) };
    NonNull::new(p.cast())
}

/// Compromete `[at, at + n)`, que debe caer en una region reservada por [`reserve`]. Las paginas
/// nuevas se leen a cero.
pub(super) fn commit(at: NonNull<u8>, n: usize) -> bool {
    // SAFETY: el llamador da un tramo de una region propia; comprometer no la mueve ni borra lo ya
    // comprometido.
    !unsafe { k32::VirtualAlloc(at.as_ptr().cast(), n, k32::MEM_COMMIT, k32::PAGE_READWRITE) }.is_null()
}

/// Devuelve entera la region que empieza en `base`.
pub(super) fn release(base: NonNull<u8>, _n: usize) {
    // SAFETY: `base` es lo que devolvio `reserve`, y su dueno se esta soltando. Con
    // `MEM_RELEASE` el tamano va a cero.
    let freed = unsafe { k32::VirtualFree(base.as_ptr().cast(), 0, k32::MEM_RELEASE) };
    debug_assert!(freed != 0, "no era la base de una region");
}
