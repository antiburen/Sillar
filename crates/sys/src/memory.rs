//! Una region de direcciones reservada que se compromete por tramos: sus bytes crecen sin moverse.
//!
//! Invariantes de [`Region`], siempre:
//! - `ptr` es la base que dio el sistema, y con ella se devuelve: no es nulo ni con `len` 0, esta alineado
//!   a [`CHUNK`] y no sale de aqui (solo rebanadas que duran lo que su prestamo; no se clona).
//! - `len <= committed <= reserved <= isize::MAX`.
//! - `[ptr, ptr + committed)` se puede leer y escribir, no tiene otro dueno y sus bytes desde `len`
//!   estan a cero.

use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;

/// Tramo en que se compromete (una pagina de WebAssembly; en Windows, ademas, la granularidad de reserva).
const CHUNK: usize = 1 << 16;
/// Lo mas que reserva una region para crecer (una que ya nazca mayor reserva lo suyo).
pub const MAX_REGION: usize = if usize::BITS >= 64 { (1u64 << 32) as usize } else { 1 << 30 };
/// Direcciones reservadas a la vez por todo el proceso.
pub const MAX_RESERVED: usize = if usize::BITS >= 64 { (1u64 << 40) as usize } else { 1 << 30 };

/// Sobrescribe `buf` con ceros de forma que el compilador no lo elimine.
pub fn wipe(buf: &mut [u8]) {
    wipe_words(buf);
}

/// Como [`wipe`], con palabras de cualquier tipo: cada una queda con su valor por defecto (cero en los enteros).
pub fn wipe_words<T: Copy + Default>(buf: &mut [T]) {
    // De ocho en ocho: el estado de un resumen se borra por cada bloque en PBKDF2, y palabra a palabra se nota.
    let (eights, rest) = buf.as_chunks_mut::<8>();
    eights.iter_mut().for_each(clear);
    rest.iter_mut().for_each(clear);
    std::sync::atomic::compiler_fence(Ordering::SeqCst);
}

/// La unica escritura volatil: el compilador no puede quitarla.
#[inline(always)]
fn clear<T: Copy + Default>(w: &mut T) {
    // SAFETY: `w` es una referencia valida, alineada y exclusiva; `T: Copy` no tiene `Drop` que saltarse.
    unsafe { std::ptr::write_volatile(w, T::default()) };
}

/// Direcciones reservadas ahora. Unico sitio donde se cuentan.
static RESERVED: AtomicUsize = AtomicUsize::new(0);

/// Bytes en una region propia. Se lee y escribe como `[u8]`.
pub struct Region {
    ptr: NonNull<u8>,
    len: usize,
    committed: usize,
    reserved: usize,
}

// SAFETY: es el unico dueno de sus bytes (como `Vec<u8>`) y no tiene mutabilidad interior: moverlo a
// otro hilo mueve la propiedad, y compartir `&Region` solo deja leer.
unsafe impl Send for Region {}
// SAFETY: la misma razon.
unsafe impl Sync for Region {}

impl Region {
    /// `len` bytes a cero que pueden llegar hasta `max` sin moverse (hasta [`MAX_REGION`]). `None` si no
    /// se puede reservar o no hay memoria.
    pub fn new(len: usize, max: usize) -> Option<Region> {
        let reserved = max.max(len).min(MAX_REGION.max(len)).checked_next_multiple_of(CHUNK)?;
        if reserved == 0 || reserved > isize::MAX as usize {
            return None;
        }
        RESERVED.try_update(Ordering::Relaxed, Ordering::Relaxed, |r| r.checked_add(reserved).filter(|t| *t <= MAX_RESERVED)).ok()?;
        let Some(ptr) = os::reserve(reserved) else {
            RESERVED.fetch_sub(reserved, Ordering::Relaxed);
            return None;
        };
        // Desde aqui, soltar `r` devuelve la region y su cuenta.
        let mut r = Region { ptr, len: 0, committed: 0, reserved };
        r.try_resize(len).then_some(r)
    }

    /// Hasta donde puede crecer.
    pub fn max_len(&self) -> usize {
        self.reserved
    }

    /// Bytes comprometidos (lo que ocupa; lo reservado sin comprometer no cuenta).
    pub fn committed(&self) -> usize {
        self.committed
    }

    /// Deja `len` bytes, los nuevos a cero. `false` (sin cambiar nada) si pasa de [`Region::max_len`] o
    /// no hay memoria.
    #[must_use]
    pub fn try_resize(&mut self, len: usize) -> bool {
        if len > self.reserved {
            return false;
        }
        if len <= self.len {
            // Lo que deja de verse queda a cero para cuando se vuelva a crecer.
            self[len..].fill(0);
        } else if len > self.committed {
            let to = len.next_multiple_of(CHUNK).min(self.reserved);
            // SAFETY: `committed < to <= reserved`, asi que el tramo cae dentro de la region.
            let at = unsafe { self.ptr.add(self.committed) };
            if !os::commit(at, to - self.committed) {
                return false;
            }
            self.committed = to;
        }
        // Al crecer, `[self.len, len)` ya esta comprometido y a cero (invariante).
        self.len = len;
        true
    }
}

impl Deref for Region {
    type Target = [u8];
    #[inline]
    fn deref(&self) -> &[u8] {
        // SAFETY: `[ptr, ptr + len)` esta comprometido (se lee a cero o con lo escrito), `len <=
        // isize::MAX` y `ptr` no es nulo; el prestamo de `self` impide que nadie escriba o libere.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }
}

impl DerefMut for Region {
    #[inline]
    fn deref_mut(&mut self) -> &mut [u8] {
        // SAFETY: como en `deref`, y `&mut self` hace este prestamo el unico.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}

impl Drop for Region {
    // Fuera de linea: el bucle del interprete mueve memorias, y con este codigo dentro iba mas lento.
    #[inline(never)]
    fn drop(&mut self) {
        // Primero la cuenta: quien lea `RESERVED` puede ver menos y pasarse un instante del tope.
        RESERVED.fetch_sub(self.reserved, Ordering::Relaxed);
        os::release(self.ptr, self.reserved);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_wiped_is_left_at_zero() {
        let mut bytes = [7u8; 33];
        wipe(&mut bytes);
        assert_eq!(bytes, [0; 33]);
        let (mut a, mut b) = ([u32::MAX; 5], [u128::MAX; 2]);
        wipe_words(&mut a);
        wipe_words(&mut b);
        assert_eq!((a, b), ([0; 5], [0; 2]));
        // Que el compilador no quite la escritura no se ve desde fuera: se mira que siga siendo volatil.
        let src = include_str!("memory.rs");
        let body = &src[src.find("\nfn clear<").unwrap() + 1..];
        assert!(body[..body.find("\n}").unwrap()].contains("std::ptr::write_volatile(w, T::default())"));
    }
}
