//! `Region` en Linux: `mmap` sin acceso, `mprotect` para comprometer y `munmap`.

use super::CHUNK;
use sillar_sys_ffi::linux as libc;
use std::ptr::NonNull;

/// Reserva `n` bytes de direcciones, sin memoria, alineados a [`CHUNK`].
pub(super) fn reserve(n: usize) -> Option<NonNull<u8>> {
    // `mmap` solo alinea a la pagina: se pide un tramo mas y se devuelve lo que sobra a los lados.
    let total = n.checked_add(CHUNK)?;
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
    // SAFETY: sin direccion fija no toca nada de lo que ya hay.
    let p = unsafe { libc::mmap(std::ptr::null_mut(), total, libc::PROT_NONE, flags, -1, 0) };
    if p == libc::MAP_FAILED {
        return None;
    }
    let p = p.cast::<u8>();
    let head = p.addr().next_multiple_of(CHUNK) - p.addr();
    // SAFETY: `head < CHUNK`, asi que `[head, head + n)` cae dentro de los `total` bytes.
    let base = unsafe { p.add(head) };
    if head > 0 {
        unmap(p, head);
    }
    let tail = total - head - n;
    if tail > 0 {
        // SAFETY: `head + n <= total`.
        unmap(unsafe { base.add(n) }, tail);
    }
    NonNull::new(base)
}

/// Compromete `[at, at + n)`, que debe caer en una region reservada por [`reserve`]. Las paginas
/// nuevas se leen a cero. Sin memoria que prometer, el nucleo contesta que no.
pub(super) fn commit(at: NonNull<u8>, n: usize) -> bool {
    // SAFETY: el llamador da un tramo de una region propia; cambiar su proteccion no la mueve ni
    // borra lo ya comprometido.
    unsafe { libc::mprotect(at.as_ptr().cast(), n, libc::PROT_READ | libc::PROT_WRITE) == 0 }
}

/// Devuelve entera la region de `n` bytes que empieza en `base`.
pub(super) fn release(base: NonNull<u8>, n: usize) {
    unmap(base.as_ptr(), n);
}

/// Solo para tramos de una region propia que nadie mas usa.
fn unmap(at: *mut u8, n: usize) {
    // SAFETY: privada de este modulo, que solo la llama con tramos de su propio `mmap`.
    let freed = unsafe { libc::munmap(at.cast(), n) };
    debug_assert!(freed == 0, "no era un tramo de una region");
}
