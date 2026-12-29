//! Pila de valores de la maquina. Lo reservado llega siempre [`WINDOW`] valores mas alla de la
//! cima: los registros del marco superior se ven como un array de tamano fijo, y con el indice
//! enmascarado el compilador sabe que cabe y no comprueba cada acceso.

use crate::value::Value;
use std::ops::{Deref, DerefMut};

/// Registros que ve el bucle rapido; las funciones con mas van por el camino general.
pub(crate) const WINDOW: usize = 1 << 12;
/// Valores que se reservan de una vez, como poco.
const STEP: usize = 1 << 12;

pub(crate) type Window = [Value; WINDOW];

/// Lo que pasa de la cima guarda restos que nadie lee: crecer la rellena antes de ensenarla.
#[derive(Default)]
pub(crate) struct Stack {
    mem: Vec<Value>,
    top: usize,
}

impl Stack {
    #[inline(always)]
    pub fn len(&self) -> usize {
        self.top
    }
    #[cold]
    #[inline(never)]
    fn grow(&mut self, top: usize) {
        let want = (top + WINDOW + STEP).max(self.mem.len() + self.mem.len() / 2);
        self.mem.reserve_exact(want - self.mem.len());
        self.mem.resize(want, Value::UNDEFINED);
    }
    /// Asegura sitio hasta `top` y la ventana de despues.
    #[inline(always)]
    fn room(&mut self, top: usize) {
        if top + WINDOW > self.mem.len() {
            self.grow(top);
        }
    }
    #[inline(always)]
    pub fn truncate(&mut self, n: usize) {
        self.top = self.top.min(n);
    }
    /// Cima en `n`: lo que se anade vale `undefined`.
    #[inline(always)]
    pub fn resize(&mut self, n: usize) {
        self.room(n);
        if n > self.top {
            self.mem[self.top..n].fill(Value::UNDEFINED);
        }
        self.top = n;
    }
    pub fn push(&mut self, v: Value) {
        self.room(self.top + 1);
        self.mem[self.top] = v;
        self.top += 1;
    }
    pub fn extend_from_slice(&mut self, s: &[Value]) {
        let end = self.top + s.len();
        self.room(end);
        self.mem[self.top..end].copy_from_slice(s);
        self.top = end;
    }
    pub fn extend_from_within(&mut self, r: std::ops::Range<usize>) {
        let end = self.top + r.len();
        self.room(end);
        self.mem.copy_within(r, self.top);
        self.top = end;
    }
    /// Los registros de un marco que empieza en `base`, por debajo de la cima.
    #[inline(always)]
    pub fn window(&mut self, base: usize) -> Option<&mut Window> {
        self.mem.get_mut(base..)?.first_chunk_mut()
    }
    /// En reposo, sin nada en la pila: devuelve lo reservado.
    pub fn trim(&mut self) {
        if self.top == 0 {
            self.mem = Vec::new();
        }
    }
}

impl Deref for Stack {
    type Target = [Value];
    #[inline(always)]
    fn deref(&self) -> &[Value] {
        &self.mem[..self.top]
    }
}
impl DerefMut for Stack {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [Value] {
        &mut self.mem[..self.top]
    }
}
