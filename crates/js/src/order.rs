//! El orden de las propiedades de las interfaces, los espacios de nombres y el objeto global, que
//! pide WebIDL y se ve al enumerarlas. En un prototipo: atributos, operaciones, metodos de
//! iteracion, constantes y `constructor`; en el objeto interfaz: `length`, `name`, `prototype`,
//! constantes, atributos estaticos y operaciones estaticas. Dentro de cada grupo, el de la
//! declaracion IDL, que da quien use el motor ([`Runtime::set_member_order`]); lo que no conoce
//! queda al final de su grupo, en el orden en que se definio.

use crate::JsError;
use crate::heap::*;
use crate::runtime::*;
use crate::value::*;
use std::collections::HashMap;

/// Lo que se sabe de una interfaz o un espacio de nombres por su nombre: la interfaz de la que
/// hereda (vacio si de ninguna) y sus miembros, separados por espacios, en el orden del IDL.
pub type MemberOrder = fn(&str) -> Option<(&'static str, &'static str)>;

/// Donde van los grupos de un prototipo o de un espacio de nombres.
const ATTRIBUTE: u8 = 1;
const OPERATION: u8 = 2;
const ITERATION: u8 = 3;
const CONSTANT: u8 = 4;
const LAST: u8 = 5;

/// Que se esta ordenando.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Prototype,
    Interface,
    Namespace,
}

/// El puesto de cada nombre de una lista de [`MemberOrder`].
pub(crate) struct Positions(HashMap<&'static str, usize>);

impl Positions {
    fn new(names: &'static str) -> Positions {
        let mut map = HashMap::new();
        for (i, n) in names.split_whitespace().enumerate() {
            map.entry(n).or_insert(i);
        }
        Positions(map)
    }

    /// El de `name`; lo que no este, detras de todo.
    pub(crate) fn of(&self, name: &str) -> usize {
        self.0.get(name).copied().unwrap_or(usize::MAX)
    }
}

impl Runtime {
    /// De donde sale el orden de los miembros dentro de cada grupo. Ha de darse antes de construir
    /// las clases.
    pub fn set_member_order(&mut self, order: MemberOrder) {
        self.member_order = Some(order);
    }

    pub(crate) fn positions(&self, name: &str) -> Positions {
        Positions::new(self.member_order.and_then(|order| order(name)).map_or("", |found| found.1))
    }

    /// Lo que se construya hasta [`Runtime::brand_built_classes`], que lo llama el navegador al
    /// acabar de instalarse, se ordena alli de una vez.
    pub fn defer_member_order(&mut self) {
        self.order_deferred = true;
    }

    /// Ordena el prototipo `proto` y el objeto interfaz `ctor`. Las claves de `placed` (las que
    /// ya habia en cada uno) no se mueven: cada una de las demas va delante de la primera que
    /// deba ir detras de ella. Sin ellas se ordena todo. Lo que ya esta en orden no reserva nada
    /// en el monton.
    pub(crate) fn order_interface(&mut self, proto: ObjId, ctor: ObjId, placed: (&[PropKey], &[PropKey])) {
        let name = self.held(ctor, atom::NAME).filter(|v| v.is_string()).and_then(|v| self.to_rust_string(v).ok()).unwrap_or_default();
        let positions = self.positions(&name);
        self.order_interface_by(proto, ctor, &positions, placed);
    }

    /// Como [`Runtime::order_interface`], con los puestos ya sacados.
    pub(crate) fn order_interface_by(&mut self, proto: ObjId, ctor: ObjId, positions: &Positions, placed: (&[PropKey], &[PropKey])) {
        self.order_object(proto, Side::Prototype, positions, placed.0);
        self.order_object(ctor, Side::Interface, positions, placed.1);
    }

    /// Pone en el orden de WebIDL los miembros de una interfaz escrita como clase de JavaScript,
    /// que nace con `constructor` delante. No toca sus descriptores ni ejecuta nada; nada para lo
    /// que no tenga un `prototype` propio.
    pub fn order_class(&mut self, ctor: Value) -> Result<(), JsError> {
        self.enter();
        self.keep(ctor);
        // Solo las del navegador: lo que la pagina puso con el mismo nombre no se toca.
        if let Some(c) = ctor.as_obj().filter(|&c| self.heap.func(c).is_some_and(|f| f.code.consts.source.is_builtin()))
            && let Some(p) = self.held(c, atom::PROTOTYPE).and_then(Value::as_obj)
        {
            self.order_interface(p, c, (&[], &[]));
        }
        self.leave(Ok(()))
    }

    /// Como [`Runtime::order_class`] para el espacio de nombres `name`, cuyo objeto es `object`:
    /// atributos, operaciones, constantes e interfaces.
    pub fn order_namespace(&mut self, object: Value, name: &str) -> Result<(), JsError> {
        self.enter();
        self.keep(object);
        if let Some(o) = object.as_obj() {
            let positions = self.positions(name);
            self.order_object(o, Side::Namespace, &positions, &[]);
        }
        self.leave(Ok(()))
    }

    /// El objeto global, cuya interfaz `[Global]` es `interface`: sus miembros, entre los sitios
    /// que ya ocupan, quedan con los que no se pueden reconfigurar primero, luego las operaciones
    /// y luego los atributos. Lo demas (los nombres de interfaz y lo del lenguaje) no se mueve.
    pub fn order_global(&mut self, interface: &str) {
        let positions = self.positions(interface);
        let global = self.global;
        let keys = self.heap.own_shape_keys(global);
        let mut members: Vec<((u8, usize), PropKey)> = Vec::new();
        let mut slots = Vec::new();
        for (i, &(key, attrs)) in keys.iter().enumerate() {
            let PropKey::Str(s) = key else { continue };
            let pos = positions.of(&self.heap.str(s).to_string());
            if pos != usize::MAX {
                let group = if attrs & A_C == 0 {
                    0
                } else if self.is_accessor(global, key, attrs) {
                    2
                } else {
                    1
                };
                members.push(((group, pos), key));
                slots.push(i);
            }
        }
        members.sort_by_key(|m| m.0);
        if slots.iter().zip(&members).any(|(&i, m)| keys[i].0 != m.1) {
            let mut sorted: Vec<PropKey> = keys.iter().map(|p| p.0).collect();
            for (&i, m) in slots.iter().zip(&members) {
                sorted[i] = m.1;
            }
            let scratch = self.new_object();
            self.heap.reorder(global, scratch, &sorted);
        }
    }

    fn order_object(&mut self, o: ObjId, side: Side, positions: &Positions, placed: &[PropKey]) {
        let keys = self.heap.own_shape_keys(o);
        let iterable = side == Side::Prototype && keys.iter().any(|p| p.0 == sym::ITERATOR || p.0 == sym::ASYNC_ITERATOR);
        let iteration = if iterable { ["entries", "keys", "values", "forEach"].map(|n| Some(self.key(n))) } else { [None; 4] };
        // Al enumerar, los simbolos salen detras de todos los nombres: solo cuenta el orden entre
        // ellos, y ahi `@@unscopables` va el primero.
        let mut symbols = Vec::new();
        let mut ranked: Vec<((u8, usize), PropKey)> = Vec::with_capacity(keys.len());
        let mut new = Vec::new();
        for &(key, attrs) in &keys {
            let pos = match key {
                PropKey::Sym(_) => {
                    symbols.push(key);
                    continue;
                }
                PropKey::Str(s) => positions.of(&self.heap.str(s).to_string()),
                PropKey::Index(_) => usize::MAX,
            };
            let group = match side {
                Side::Interface => self.static_rank(o, key, attrs),
                Side::Prototype => self.member_rank(o, key, attrs, &iteration),
                Side::Namespace => self.namespace_rank(o, key, attrs),
            };
            // `length`, `name` y `prototype` se quedan como nacen.
            let pos = if side == Side::Interface && group == 0 { 0 } else { pos };
            if placed.contains(&key) {
                ranked.push(((group, pos), key));
            } else {
                new.push(((group, pos), key));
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

    /// Una interfaz de un espacio de nombres es una funcion con `prototype` propio.
    fn namespace_rank(&mut self, o: ObjId, key: PropKey, attrs: u8) -> u8 {
        if self.is_accessor(o, key, attrs) {
            ATTRIBUTE
        } else if self.is_constant(o, key, attrs) {
            CONSTANT
        } else if self.held(o, key).and_then(Value::as_obj).is_some_and(|f| self.held(f, atom::PROTOTYPE).is_some()) {
            LAST
        } else {
            OPERATION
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
