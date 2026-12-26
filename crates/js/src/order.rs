//! El orden de las propiedades de una interfaz, que pide WebIDL (se ve al enumerarlas). En el
//! prototipo: atributos, operaciones, metodos de iteracion, constantes y `constructor`. En el objeto
//! interfaz: `length`, `name`, `prototype`, constantes, atributos estaticos y operaciones
//! estaticas. Dentro de cada grupo queda el orden en que se definieron, que es el del IDL.

use crate::JsError;
use crate::heap::*;
use crate::runtime::*;
use crate::value::*;

/// Donde van los grupos de un prototipo: `constructor`, el ultimo.
const ATTRIBUTE: u8 = 1;
const OPERATION: u8 = 2;
const ITERATION: u8 = 3;
const CONSTANT: u8 = 4;
const LAST: u8 = 5;

impl Runtime {
    /// Ordena el prototipo `proto` y el objeto interfaz `ctor`. Las claves de `placed` (las que
    /// ya habia en cada uno) no se mueven: cada una de las demas va delante de la primera de un
    /// grupo posterior. Sin ellas se ordena todo. Lo que ya esta en orden no reserva nada en el
    /// monton.
    pub(crate) fn order_interface(&mut self, proto: ObjId, ctor: ObjId, placed: (&[PropKey], &[PropKey])) {
        self.order_object(proto, false, placed.0);
        self.order_object(ctor, true, placed.1);
    }

    /// Pone en el orden de WebIDL los miembros de una interfaz escrita como clase de JavaScript,
    /// que nace con `constructor` delante. No toca sus descriptores ni ejecuta nada; nada para lo
    /// que no tenga un `prototype` propio.
    pub fn order_class(&mut self, ctor: Value) -> Result<(), JsError> {
        self.enter();
        self.keep(ctor);
        if let Some(c) = ctor.as_obj().filter(|&c| matches!(self.heap.obj(c).kind, Kind::Func(_)))
            && let Some(p) = self.held(c, atom::PROTOTYPE).and_then(Value::as_obj)
        {
            self.order_interface(p, c, (&[], &[]));
        }
        self.leave(Ok(()))
    }

    fn order_object(&mut self, o: ObjId, interface: bool, placed: &[PropKey]) {
        let keys = self.heap.own_shape_keys(o);
        let iterable = !interface && keys.iter().any(|p| p.0 == sym::ITERATOR || p.0 == sym::ASYNC_ITERATOR);
        let iteration = if iterable { ["entries", "keys", "values", "forEach"].map(|n| Some(self.key(n))) } else { [None; 4] };
        // Al enumerar, los simbolos salen detras de todos los nombres: solo cuenta el orden entre
        // ellos, y ahi `@@unscopables` va el primero.
        let mut symbols = Vec::new();
        let mut ranked: Vec<(u8, PropKey)> = Vec::with_capacity(keys.len());
        let mut new = Vec::new();
        for &(key, attrs) in &keys {
            if let PropKey::Sym(_) = key {
                symbols.push(key);
                continue;
            }
            let rank = if interface { self.static_rank(o, key, attrs) } else { self.member_rank(o, key, attrs, &iteration) };
            if placed.contains(&key) {
                ranked.push((rank, key));
            } else {
                new.push((rank, key));
            }
        }
        for (rank, key) in new {
            let at = ranked.iter().position(|p| p.0 > rank).unwrap_or(ranked.len());
            ranked.insert(at, (rank, key));
        }
        let unscopables = symbols.iter().position(|&k| k == sym::UNSCOPABLES).filter(|&at| at > 0 && !placed.contains(&sym::UNSCOPABLES));
        let named = keys.iter().map(|p| p.0).filter(|k| !matches!(k, PropKey::Sym(_)));
        if unscopables.is_none() && named.eq(ranked.iter().map(|p| p.1)) {
            return;
        }
        if let Some(at) = unscopables {
            symbols[..=at].rotate_right(1);
        }
        let order: Vec<PropKey> = ranked.into_iter().map(|p| p.1).chain(symbols).collect();
        let scratch = self.new_object();
        self.heap.reorder(o, scratch, &order);
    }

    fn member_rank(&mut self, o: ObjId, key: PropKey, attrs: u8, iteration: &[Option<PropKey>; 4]) -> u8 {
        match key {
            atom::CONSTRUCTOR => LAST,
            _ if iteration.contains(&Some(key)) => ITERATION,
            _ if self.is_accessor(o, key, attrs) => ATTRIBUTE,
            _ if self.is_constant(o, key, attrs) => CONSTANT,
            _ => OPERATION,
        }
    }

    fn static_rank(&mut self, o: ObjId, key: PropKey, attrs: u8) -> u8 {
        match key {
            atom::LENGTH | atom::NAME | atom::PROTOTYPE => 0,
            _ if self.is_constant(o, key, attrs) => 1,
            _ if self.is_accessor(o, key, attrs) => 2,
            _ => 3,
        }
    }

    /// Un accesor de verdad, creado o no: un metodo o un dato pendientes tambien se guardan en
    /// una celda, pero con el primer valor vacio (ver `lazy`).
    fn is_accessor(&mut self, o: ObjId, key: PropKey, attrs: u8) -> bool {
        attrs & A_ACC != 0 && self.held(o, key).and_then(Value::as_cell).is_some_and(|c| !self.heap.cells.items[c.0 as usize].0.is_empty())
    }

    /// Una constante: un dato que se enumera y ni se cambia ni se borra, y no es una funcion.
    fn is_constant(&mut self, o: ObjId, key: PropKey, attrs: u8) -> bool {
        attrs == A_E && self.held(o, key).is_some_and(|v| !v.is_object())
    }

    fn held(&mut self, o: ObjId, key: PropKey) -> Option<Value> {
        let (slot, _) = self.heap.lookup(self.heap.obj(o).shape, key)?;
        self.heap.obj(o).slots.get(slot as usize).copied()
    }
}
