//! Los bytes de una memoria propia: un `Vec<u8>` corriente o una [`Region`], que crece sin moverse.

use sillar_sys::memory::Region;
use std::ops::{Deref, DerefMut};

/// Un bloque de bytes que puede crecer. Se lee y escribe como `[u8]`.
pub struct LinearBytes(Back);

enum Back {
    Heap(Vec<u8>),
    Region(Region),
}

impl LinearBytes {
    pub const fn new() -> LinearBytes {
        LinearBytes(Back::Heap(Vec::new()))
    }

    /// `len` bytes a cero en una region que puede llegar hasta `max` sin moverse (hasta
    /// [`sillar_sys::memory::MAX_REGION`]). Si no se puede reservar, van al monton. `None` si no hay memoria.
    pub fn reserve(len: usize, max: usize) -> Option<LinearBytes> {
        if let Some(r) = Region::new(len, max) {
            return Some(LinearBytes(Back::Region(r)));
        }
        let mut v = Vec::new();
        v.try_reserve_exact(len).ok()?;
        v.resize(len, 0);
        Some(v.into())
    }

    /// Bytes que ocupa (lo reservado sin comprometer no cuenta).
    pub fn capacity(&self) -> usize {
        match &self.0 {
            Back::Heap(v) => v.capacity(),
            Back::Region(r) => r.committed(),
        }
    }

    /// Si la base no se mueve al crecer hasta `len` bytes.
    pub fn stays_put(&self, len: usize) -> bool {
        matches!(&self.0, Back::Region(r) if len <= r.max_len())
    }

    /// Deja `len` bytes, los nuevos a cero. `false` (sin cambiar nada) si no hay memoria.
    #[must_use]
    pub fn try_resize(&mut self, len: usize) -> bool {
        match &mut self.0 {
            Back::Heap(v) => {
                if len > v.len() && v.try_reserve_exact(len - v.len()).is_err() {
                    return false;
                }
                v.resize(len, 0);
                true
            }
            Back::Region(r) if len <= r.max_len() => r.try_resize(len),
            // La region no da mas: otra (o el monton) y copia.
            Back::Region(r) => {
                let Some(mut next) = LinearBytes::reserve(len, len) else { return false };
                next[..r.len()].copy_from_slice(r);
                *self = next;
                true
            }
        }
    }

    /// Como `Vec::shrink_to_fit`; en una region no hace nada.
    pub fn shrink_to_fit(&mut self) {
        if let Back::Heap(v) = &mut self.0 {
            v.shrink_to_fit();
        }
    }

    /// Los bytes como `Vec` (sin copiar si ya lo son).
    pub fn into_vec(self) -> Vec<u8> {
        match self.0 {
            Back::Heap(v) => v,
            Back::Region(r) => r.to_vec(),
        }
    }
}

impl From<Vec<u8>> for LinearBytes {
    fn from(v: Vec<u8>) -> LinearBytes {
        LinearBytes(Back::Heap(v))
    }
}

// Ni el contenido ni la direccion: solo cuanto hay.
impl std::fmt::Debug for LinearBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LinearBytes {{ len: {} }}", self.len())
    }
}

impl Default for LinearBytes {
    fn default() -> LinearBytes {
        LinearBytes::new()
    }
}

impl Deref for LinearBytes {
    type Target = [u8];
    #[inline]
    fn deref(&self) -> &[u8] {
        match &self.0 {
            Back::Heap(v) => v,
            Back::Region(r) => r,
        }
    }
}

impl DerefMut for LinearBytes {
    #[inline]
    fn deref_mut(&mut self) -> &mut [u8] {
        match &mut self.0 {
            Back::Heap(v) => v,
            Back::Region(r) => r,
        }
    }
}
