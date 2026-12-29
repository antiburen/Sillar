//! [`Slots`]: las ranuras de un objeto. Las dos primeras van dentro del propio objeto y el resto, en un bloque
//! aparte: casi todos los objetos que se crean y mueren enseguida tienen una o dos propiedades y asi no piden memoria.

use crate::value::Value;
use sillar_js_mem::ThinVec;
use std::ops::{Index, IndexMut};

/// Ranuras dentro del objeto.
pub(crate) const INLINE: usize = 2;
/// Capacidad de los bloques que se guardan al morir su objeto para el siguiente que haga falta.
pub(crate) const SPARE: usize = 3;
/// Lo que ocupa uno de esos bloques, con su cabecera.
pub(crate) const SPARE_BYTES: usize = (SPARE + 1) * 8;

/// Las ranuras, por posicion. Las que aun no existen de las de dentro valen `Value::VACANT`, que no sale de aqui.
#[derive(Clone)]
pub(crate) struct Slots {
    near: [Value; INLINE],
    more: ThinVec<Value>,
}
const _: () = assert!(size_of::<Slots>() == 24);

impl Default for Slots {
    #[inline(always)]
    fn default() -> Slots {
        Slots { near: [Value::VACANT; INLINE], more: ThinVec::new() }
    }
}

impl Slots {
    /// Vacias, con `more` como sitio para lo que no quepa dentro.
    #[inline(always)]
    pub fn with(more: ThinVec<Value>) -> Slots {
        debug_assert!(more.is_empty());
        Slots { more, ..Slots::default() }
    }
    #[inline]
    pub fn len(&self) -> usize {
        if self.near[1] != Value::VACANT { INLINE + self.more.len() } else { (self.near[0] != Value::VACANT) as usize }
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.near[0] == Value::VACANT
    }
    /// Cuantas caben sin pedir memoria.
    pub fn capacity(&self) -> usize {
        INLINE + self.more.capacity()
    }
    /// Lo que ocupan fuera del objeto.
    #[inline(always)]
    pub fn bytes(&self) -> usize {
        if self.more.is_unallocated() { 0 } else { (self.more.capacity() + 1) * 8 }
    }
    /// El bloque de fuera, que deja de ser suyo.
    #[inline(always)]
    pub fn take_more(&mut self) -> ThinVec<Value> {
        std::mem::take(&mut self.more)
    }
    #[inline]
    pub fn get(&self, i: usize) -> Option<&Value> {
        match self.near.get(i) {
            Some(v) => Some(v).filter(|v| **v != Value::VACANT),
            None => self.more.get(i - INLINE),
        }
    }
    #[inline]
    pub fn get_mut(&mut self, i: usize) -> Option<&mut Value> {
        match self.near.get_mut(i) {
            Some(v) => Some(v).filter(|v| **v != Value::VACANT),
            None => self.more.get_mut(i - INLINE),
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = &Value> {
        self.near.iter().filter(|v| **v != Value::VACANT).chain(self.more.iter())
    }
    /// Anade una ranura; si hace falta el primer bloque de fuera, de `spare`. Devuelve lo que crece [`Slots::bytes`]
    /// sin contar lo que sale de `spare`, que ya contaba.
    #[inline(always)]
    #[must_use]
    pub fn push(&mut self, spare: &mut Vec<ThinVec<Value>>, v: Value) -> usize {
        for near in &mut self.near {
            if *near == Value::VACANT {
                *near = v;
                return 0;
            }
        }
        if self.more.len() < self.more.capacity() {
            self.more.push(v);
            return 0;
        }
        self.push_more(spare, v)
    }
    #[inline(never)]
    fn push_more(&mut self, spare: &mut Vec<ThinVec<Value>>, v: Value) -> usize {
        let before = self.bytes();
        if before == 0 {
            if let Some(m) = spare.pop() {
                self.more = m;
                self.more.push(v);
                return 0;
            }
            self.more = ThinVec::with_capacity(SPARE);
        }
        self.more.push(v);
        self.bytes() - before
    }
    /// Pone `vals` en unas vacias.
    #[inline]
    pub fn fill(&mut self, vals: &[Value]) {
        debug_assert!(self.is_empty() && !vals.contains(&Value::VACANT));
        let (near, more) = vals.split_at(vals.len().min(INLINE));
        self.near[..near.len()].copy_from_slice(near);
        self.more.extend_from_slice(more);
    }
    /// Copia en unas vacias las de `from`.
    #[inline]
    pub fn copy_from(&mut self, from: &Slots) {
        debug_assert!(self.is_empty());
        self.near = from.near;
        self.more.extend_from_slice(&from.more);
    }
    /// Que haya al menos `n`: las que falten valen `EMPTY`.
    pub fn grow_to(&mut self, n: usize) {
        for near in self.near.iter_mut().take(n) {
            if *near == Value::VACANT {
                *near = Value::EMPTY;
            }
        }
        if n > INLINE + self.more.len() {
            self.more.resize(n - INLINE, Value::EMPTY);
        }
    }
}

impl Index<usize> for Slots {
    type Output = Value;
    #[inline(always)]
    fn index(&self, i: usize) -> &Value {
        match self.near.get(i) {
            Some(v) => {
                debug_assert!(*v != Value::VACANT);
                v
            }
            None => &self.more[i - INLINE],
        }
    }
}
impl IndexMut<usize> for Slots {
    #[inline(always)]
    fn index_mut(&mut self, i: usize) -> &mut Value {
        match self.near.get_mut(i) {
            Some(v) => {
                debug_assert!(*v != Value::VACANT);
                v
            }
            None => &mut self.more[i - INLINE],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_comportan_como_un_vector() {
        let mut spare = vec![ThinVec::with_capacity(SPARE)];
        let (mut s, mut v) = (Slots::default(), Vec::new());
        let mut grown = 0;
        for i in 0..40 {
            assert_eq!((s.len(), s.is_empty(), s.get(i).is_none(), s.get_mut(i).is_none()), (i, i == 0, true, true));
            grown += s.push(&mut spare, Value::int(i as i32));
            v.push(Value::int(i as i32));
            assert_eq!(s.iter().copied().collect::<Vec<_>>(), v);
            assert_eq!((s[i], s.get(i / 2)), (v[i], v.get(i / 2)));
            // El primer bloque sale de la reserva, que ya contaba.
            assert_eq!(grown + if i < INLINE { 0 } else { SPARE_BYTES }, s.bytes());
        }
        s[1] = Value::NULL;
        s[9] = Value::NULL;
        assert_eq!((s[1], s[9], spare.len()), (Value::NULL, Value::NULL, 0));
        let mut t = Slots::with(ThinVec::with_capacity(3));
        t.copy_from(&s);
        assert_eq!(t.iter().collect::<Vec<_>>(), s.iter().collect::<Vec<_>>());
    }

    #[test]
    fn llenar_y_crecer() {
        for n in 0..8 {
            let vals: Vec<Value> = (0..n).map(Value::int).collect();
            let mut s = Slots::default();
            s.fill(&vals);
            assert_eq!((s.len(), s.iter().copied().collect::<Vec<_>>()), (vals.len(), vals.clone()));
            s.grow_to(5);
            assert_eq!(s.len(), vals.len().max(5));
            assert!((vals.len()..5).all(|i| s[i] == Value::EMPTY));
        }
    }
}
