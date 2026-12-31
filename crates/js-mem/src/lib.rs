//! [`ThinVec`]: un vector que ocupa un puntero, con la longitud y la capacidad delante de los elementos.
//!
//! Es uno de los pocos crates con `unsafe` (ver `docs/RULES.md`, regla 3). Esta aparte porque los objetos del motor de
//! JavaScript caben en una linea de cache solo si sus ranuras de desborde ocupan 8 bytes, y la biblioteca estandar
//! solo tiene vectores de 24. Guarda elementos `Copy`, sin destructor: soltar un vector es devolver su bloque. La API
//! es segura: ningun llamador puede causar comportamiento indefinido.
#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks, clippy::missing_safety_doc)]
#![doc(test(attr(forbid(unsafe_code))))]

extern crate alloc;

use alloc::alloc::{Layout, alloc, dealloc, handle_alloc_error, realloc};
use core::marker::PhantomData;
use core::ops::{Deref, DerefMut};
use core::ptr::NonNull;
use core::slice;

/// Lo que va delante de los elementos. Mide 8 bytes y esta alineado a 8, asi que los elementos (alineados a 8 como
/// mucho, ver `CHECK`) van justo detras.
#[repr(C, align(8))]
struct Head {
    len: u32,
    cap: u32,
}

/// Vector de elementos `Copy` que ocupa un puntero; vacio y sin capacidad, no reserva nada.
///
/// Invariante: con `Some(p)`, `p` viene de `alloc`/`realloc` con [`ThinVec::layout`] de `cap`, sigue reservado, es solo
/// de este vector, `len <= cap` y los `len` primeros elementos estan inicializados.
pub struct ThinVec<T: Copy> {
    head: Option<NonNull<Head>>,
    items: PhantomData<T>,
}

// SAFETY: el bloque es solo de este vector, como el de un `Vec<T>`: pasarlo a otro hilo pasa sus `T`.
unsafe impl<T: Copy + Send> Send for ThinVec<T> {}
// SAFETY: con `&ThinVec` solo se leen elementos, como con `&Vec<T>`.
unsafe impl<T: Copy + Sync> Sync for ThinVec<T> {}

impl<T: Copy> ThinVec<T> {
    const CHECK: () = assert!(align_of::<T>() <= align_of::<Head>() && size_of::<T>() > 0);

    pub const fn new() -> ThinVec<T> {
        ThinVec { head: None, items: PhantomData }
    }
    /// Con sitio para `cap` elementos.
    pub fn with_capacity(cap: usize) -> ThinVec<T> {
        let mut v = ThinVec::new();
        if cap > 0 {
            v.set_capacity(cap);
        }
        v
    }
    /// El bloque de `cap` elementos. Entra en panico si no cabe en la memoria direccionable.
    fn layout(cap: usize) -> Layout {
        let () = Self::CHECK;
        let bytes = cap.checked_mul(size_of::<T>()).and_then(|n| n.checked_add(size_of::<Head>()));
        match bytes.map(|n| Layout::from_size_align(n, align_of::<Head>())) {
            Some(Ok(l)) => l,
            _ => panic!("capacity overflow"),
        }
    }
    #[inline(always)]
    pub fn len(&self) -> usize {
        // SAFETY: por el invariante, `p` apunta a una cabecera inicializada de este vector.
        self.head.map_or(0, |p| unsafe { p.as_ref() }.len as usize)
    }
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    #[inline(always)]
    pub fn capacity(&self) -> usize {
        // SAFETY: como en `len`.
        self.head.map_or(0, |p| unsafe { p.as_ref() }.cap as usize)
    }
    /// Sin bloque reservado: soltarlo no hace nada.
    #[inline(always)]
    pub fn is_unallocated(&self) -> bool {
        self.head.is_none()
    }
    /// Cambia la capacidad a `cap`, mayor que cero y no menor que la longitud.
    #[cold]
    #[inline(never)]
    fn set_capacity(&mut self, cap: usize) {
        assert!(cap > 0 && cap >= self.len());
        let Ok(cap32) = u32::try_from(cap) else { panic!("capacity overflow") };
        let new = Self::layout(cap);
        let raw = match self.head {
            // SAFETY: `new` no mide cero: lleva la cabecera.
            None => unsafe { alloc(new) },
            // SAFETY: `p` se reservo con el `layout` de la capacidad actual (invariante) y el tamano nuevo no es cero ni
            // pasa de `isize::MAX`: lo ha comprobado `Layout`.
            Some(p) => unsafe { realloc(p.as_ptr().cast(), Self::layout(self.capacity()), new.size()) },
        };
        let Some(p) = NonNull::new(raw.cast::<Head>()) else { handle_alloc_error(new) };
        let len = if self.head.is_some() {
            // SAFETY: `realloc` conserva el contenido: la cabecera sigue inicializada.
            unsafe { p.as_ref() }.len
        } else {
            0
        };
        // SAFETY: `p` apunta a un bloque recien reservado, alineado y con sitio para la cabecera.
        unsafe { p.write(Head { len, cap: cap32 }) };
        self.head = Some(p);
    }
    #[inline(always)]
    fn data(p: NonNull<Head>) -> *mut T {
        // SAFETY: el bloque empieza por la cabecera: el puntero de despues sigue dentro de el o justo en su final.
        unsafe { p.as_ptr().add(1) }.cast()
    }
    #[inline(always)]
    pub fn push(&mut self, v: T) {
        let len = self.len();
        if len == self.capacity() {
            self.set_capacity((len * 2).max(4));
        }
        if let Some(mut p) = self.head {
            // SAFETY: tras lo anterior `len < cap`: el hueco esta dentro del bloque y es solo de este vector; una vez
            // escrito, contarlo mantiene el invariante.
            unsafe {
                Self::data(p).add(len).write(v);
                p.as_mut().len = len as u32 + 1;
            }
        }
    }
    /// Se queda con los `n` primeros, si tiene mas.
    #[inline]
    pub fn truncate(&mut self, n: usize) {
        if let Some(mut p) = self.head
            && n < self.len()
        {
            // SAFETY: como en `len`, y en exclusiva por `&mut self`; acortar no ensena nada sin inicializar.
            unsafe { p.as_mut() }.len = n as u32;
        }
    }
    #[inline]
    pub fn clear(&mut self) {
        self.truncate(0);
    }
    /// Longitud `n`: lo que se anade vale `v`.
    pub fn resize(&mut self, n: usize, v: T) {
        self.truncate(n);
        let cap = self.capacity();
        if n > cap {
            // Quien crece de uno en uno (las propiedades de un objeto usado como diccionario) no puede pedir un
            // bloque cada vez: desde 8, un cuarto mas. Impar, para que con la cabecera salgan multiplos de 16 bytes,
            // que es lo que el monticulo da de todas formas.
            self.set_capacity(if n < 8 { n | 1 } else { n.max(cap + cap / 4) | 1 });
        }
        for _ in self.len()..n {
            self.push(v);
        }
    }
    pub fn extend_from_slice(&mut self, s: &[T]) {
        let need = self.len() + s.len();
        if need > self.capacity() {
            self.set_capacity(need);
        }
        for &v in s {
            self.push(v);
        }
    }
}

impl<T: Copy> Drop for ThinVec<T> {
    #[inline]
    fn drop(&mut self) {
        if let Some(p) = self.head {
            // SAFETY: `p` se reservo con este `layout` (invariante) y nadie lo usa despues; los `T: Copy` no tienen
            // destructor.
            unsafe { dealloc(p.as_ptr().cast(), Self::layout(self.capacity())) };
        }
    }
}

impl<T: Copy> Deref for ThinVec<T> {
    type Target = [T];
    #[inline(always)]
    fn deref(&self) -> &[T] {
        match self.head {
            // SAFETY: los `len` primeros estan inicializados y dentro del bloque (invariante), que vive lo que `self`.
            Some(p) => unsafe { slice::from_raw_parts(Self::data(p), self.len()) },
            None => &[],
        }
    }
}
impl<T: Copy> DerefMut for ThinVec<T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [T] {
        match self.head {
            // SAFETY: como en `deref`, y en exclusiva por `&mut self`.
            Some(p) => unsafe { slice::from_raw_parts_mut(Self::data(p), self.len()) },
            None => &mut [],
        }
    }
}
impl<T: Copy> Default for ThinVec<T> {
    #[inline(always)]
    fn default() -> ThinVec<T> {
        ThinVec::new()
    }
}
impl<T: Copy> Clone for ThinVec<T> {
    fn clone(&self) -> ThinVec<T> {
        let mut v = ThinVec::with_capacity(self.len());
        v.extend_from_slice(self);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::ThinVec;
    use alloc::vec::Vec;

    #[test]
    fn crecer_de_uno_en_uno_pide_pocos_bloques() {
        let mut a = ThinVec::<u64>::new();
        let (mut blocks, mut cap) = (0, 0);
        for n in 1..=10_000 {
            a.resize(n, n as u64);
            if a.capacity() != cap {
                (blocks, cap) = (blocks + 1, a.capacity());
            }
            // Sin gastar de mas: en los pequenos, como mucho el hueco que ya daba el monticulo.
            assert!(cap <= if n < 8 { n | 1 } else { n + n / 4 + 1 }, "{n}: {cap}");
        }
        assert!(blocks < 50, "{blocks} bloques");
        assert!(a.iter().enumerate().all(|(i, &v)| v == i as u64 + 1));
    }

    /// Hace lo mismo que un `Vec` con una secuencia larga de operaciones al azar.
    #[test]
    fn hace_lo_mismo_que_un_vec() {
        let (mut a, mut b, mut x) = (ThinVec::<u64>::new(), Vec::<u64>::new(), 7u64);
        for _ in 0..200_000 {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let (op, n) = (x >> 60, (x >> 32) as usize % 40);
            match op {
                0 => a.truncate(n),
                1 => a.resize(n, x),
                2 => a.extend_from_slice(&b),
                3 => a.clear(),
                4 => a = a.clone(),
                _ => a.push(x),
            }
            match op {
                0 => b.truncate(n),
                1 => b.resize(n, x),
                2 => b.extend_from_within(..),
                3 => b.clear(),
                4 => {}
                _ => b.push(x),
            }
            if b.len() > 500 {
                (a, b) = (ThinVec::with_capacity(3), Vec::new());
            }
            assert_eq!(&a[..], &b[..]);
            assert!(a.len() <= a.capacity());
            if let (Some(p), Some(q)) = (a.last_mut(), b.last_mut()) {
                (*p, *q) = (!*p, !*q);
            }
        }
    }

    #[test]
    fn vacio_no_reserva() {
        let v = ThinVec::<u64>::new();
        assert!(v.is_unallocated() && v.is_empty() && v.capacity() == 0);
        assert_eq!(size_of_val(&v), size_of::<usize>());
        assert!(ThinVec::<u64>::with_capacity(0).is_unallocated());
    }

    #[test]
    #[should_panic(expected = "capacity overflow")]
    fn una_capacidad_imposible_no_reserva() {
        let _ = ThinVec::<u64>::with_capacity(usize::MAX / 4);
    }
}
