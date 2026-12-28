//! Objetos integrados. Este modulo contiene las utilidades comunes y el arranque.

pub(crate) use crate::heap::*;
pub(crate) use crate::object::*;
pub(crate) use crate::runtime::*;
pub(crate) use crate::strings::{Str, StrBuf, View};
pub(crate) use crate::value::*;

mod array;
mod collections;
pub(crate) use collections::schedule_cleanup;
pub(crate) mod date;
pub(crate) mod error;
mod from_async;
mod function;
pub(crate) use function::function_text;
mod global;
pub(crate) mod iter;
pub(crate) mod json;
mod math;
mod math_exact;
mod number;
mod object;
pub(crate) use object::object_to_string;
pub(crate) mod promise;
mod proxy;
mod reflect;
mod regexp;
pub use regexp::{Matcher, identifier_char, pattern_matches};
mod string;
pub(crate) mod symbol;

impl Runtime {
    /// Funcion nativa con selector y dato asociado.
    pub(crate) fn native_data(&mut self, name: &str, len: u32, f: NativeFn, magic: i32, data: Value) -> ObjId {
        let proto = Value::obj(self.proto(P::Function));
        let o = self.alloc(Object {
            proto: proto.into(),
            kind: if data.is_undefined() { Kind::Native(f, magic) } else { Kind::NativeData(f, data) },
            len: if data.is_undefined() { 0 } else { magic as u32 },
            flags: oflags::EXTENSIBLE | oflags::CALLABLE,
            ..Object::default()
        });
        let n = if name.is_empty() { Value::str(sk(atom::EMPTY)) } else { Value::str(self.intern(name)) };
        self.set_fn_props(o, Value::number(len as f64), n, false);
        o
    }
    pub(crate) fn native_fn(&mut self, name: &str, len: u32, f: NativeFn) -> ObjId {
        self.native_data(name, len, f, 0, Value::UNDEFINED)
    }
    /// Define un metodo (escribible, configurable, no enumerable).
    pub(crate) fn method(&mut self, o: ObjId, name: &str, len: u32, f: NativeFn) -> ObjId {
        let func = self.native_fn(name, len, f);
        let k = self.key(name);
        self.def(o, k, Value::obj(func), A_WC);
        func
    }
    pub(crate) fn method_magic(&mut self, o: ObjId, name: &str, len: u32, f: NativeFn, magic: i32) -> ObjId {
        let func = self.native_data(name, len, f, magic, Value::UNDEFINED);
        let k = self.key(name);
        self.def(o, k, Value::obj(func), A_WC);
        func
    }
    pub(crate) fn method_key(&mut self, o: ObjId, key: PropKey, name: &str, len: u32, f: NativeFn) -> ObjId {
        let func = self.native_fn(name, len, f);
        self.def(o, key, Value::obj(func), A_WC);
        func
    }
    /// Define un accesor con getter y setter opcional.
    pub(crate) fn accessor(&mut self, o: ObjId, key: PropKey, name: &str, get: Option<NativeFn>, set: Option<NativeFn>) {
        let g = match get {
            Some(f) => Value::obj(self.native_fn(&format!("get {name}"), 0, f)),
            None => Value::UNDEFINED,
        };
        let s = match set {
            Some(f) => Value::obj(self.native_fn(&format!("set {name}"), 1, f)),
            None => Value::UNDEFINED,
        };
        let _ = self.define(o, key, Desc::accessor(g, s, A_C));
    }
    pub(crate) fn getter(&mut self, o: ObjId, name: &str, f: NativeFn) {
        let k = self.key(name);
        self.accessor(o, k, name, Some(f), None);
    }
    pub(crate) fn getter_magic(&mut self, o: ObjId, name: &str, f: NativeFn, magic: i32) {
        let g = self.native_data(&format!("get {name}"), 0, f, magic, Value::UNDEFINED);
        let k = self.key(name);
        let _ = self.define(o, k, Desc::accessor(Value::obj(g), Value::UNDEFINED, A_C));
    }
    /// Constante: ni escribible, ni enumerable, ni configurable.
    pub(crate) fn constant(&mut self, o: ObjId, name: &str, v: Value) {
        let k = self.key(name);
        self.def(o, k, v, 0);
    }
    pub(crate) fn tag(&mut self, o: ObjId, name: &str) {
        let v = self.str(name);
        self.def(o, sym::TO_STRING_TAG, v, A_C);
    }
    /// Crea un constructor nativo enlazado con su prototipo y lo publica como global.
    pub(crate) fn make_ctor(&mut self, name: &str, len: u32, f: NativeFn, proto: ObjId) -> ObjId {
        let c = self.native_fn(name, len, f);
        self.heap.obj_mut(c).flags |= oflags::CTOR;
        self.heap.add_prop(c, atom::PROTOTYPE, 0, Value::obj(proto));
        self.def(proto, atom::CONSTRUCTOR, Value::obj(c), A_WC);
        let k = self.key(name);
        let g = self.global;
        self.def(g, k, Value::obj(c), A_WC);
        c
    }
    pub(crate) fn species_getter(&mut self, ctor: ObjId) {
        self.accessor(ctor, sym::SPECIES, "[Symbol.species]", Some(return_this), None);
    }
    /// Si `c[Symbol.species]` es el getter de fabrica: leerlo da `c` sin ejecutar nada del script.
    pub(crate) fn species_is_self(&mut self, c: ObjId) -> bool {
        matches!(self.own(c, sym::SPECIES), Own::Acc(g, ..) if g.as_obj().is_some_and(|g|
            matches!(self.heap.obj(g).kind, Kind::Native(f, _) if std::ptr::fn_addr_eq(f, return_this as NativeFn))))
    }
    /// SpeciesConstructor(O, default).
    pub(crate) fn species_ctor(&mut self, o: ObjId, default: Value) -> Res<Value> {
        let c = self.get_o(o, atom::CONSTRUCTOR)?;
        if c.is_undefined() {
            return Ok(default);
        }
        let Some(co) = c.as_obj() else { return Err(self.type_err("object.constructor is not an object")) };
        // Con el getter de fabrica como propiedad propia, la especie es `c`: no hace falta llamarlo.
        if self.species_is_self(co) && self.is_ctor(c) {
            return Ok(c);
        }
        let s = self.get_o(co, sym::SPECIES)?;
        if s.is_nullish() {
            return Ok(default);
        }
        if self.is_ctor(s) {
            return Ok(s);
        }
        Err(self.type_err("object.constructor[Symbol.species] is not a constructor"))
    }
    /// Dato asociado a la funcion nativa en ejecucion.
    pub(crate) fn fn_data(&self, a: &Args) -> (i32, Value) {
        let o = self.heap.obj(a.callee);
        match o.kind {
            Kind::Native(_, m) => (m, Value::UNDEFINED),
            Kind::NativeData(_, d) => (o.len as i32, d),
            _ => (0, Value::UNDEFINED),
        }
    }
    /// Objeto `{ value, done }`.
    pub(crate) fn iter_result(&mut self, value: Value, done: bool) -> Value {
        let o = self.new_object();
        self.heap.add_prop(o, atom::VALUE, A_WEC, value);
        self.heap.add_prop(o, atom::DONE, A_WEC, Value::boolean(done));
        Value::obj(o)
    }
    /// Congela un objeto (Object.freeze).
    pub(crate) fn freeze(&mut self, o: ObjId) -> Res<()> {
        self.set_integrity(o, true).map(|_| ())
    }
    pub(crate) fn set_integrity(&mut self, o: ObjId, frozen: bool) -> Res<bool> {
        if !self.prevent_extensions(o)? {
            return Ok(false);
        }
        if let Kind::Typed(_) = self.heap.obj(o).kind
            && frozen
            && self.typed_len(o) > 0
        {
            return Err(self.type_err("Cannot freeze array buffer views with elements"));
        }
        // Con forma compartida los atributos van por transiciones: la via general pasaba el
        // objeto a diccionario, veinte veces mas cara y con las lecturas mas lentas.
        if matches!(self.heap.obj(o).kind, Kind::Plain) && !self.heap.is_dict(self.heap.obj(o).shape) {
            let keys = self.heap.own_shape_keys(o).into_iter();
            // Las pendientes van como accesor pero son de datos: tambien pierden la escritura.
            let changes: Vec<_> =
                keys.map(|(k, a)| (k, a & !(if frozen && (a & A_ACC == 0 || self.pending_data(o, k).is_some()) { A_W | A_C } else { A_C }))).collect();
            let scratch = self.new_object();
            self.heap.retag(o, scratch, &changes);
            return Ok(true);
        }
        let keys = self.own_keys(o)?;
        for &k in &keys {
            self.keep_key(k);
        }
        for k in keys {
            let mut d = Desc { value: Value::UNDEFINED, get: Value::UNDEFINED, set: Value::UNDEFINED, attrs: 0, has: H_C };
            if frozen && self.pending_data(o, k).is_some() {
                d.has |= H_W;
            } else if frozen {
                match self.get_own(o, k)? {
                    None => continue,
                    Some(cur) if cur.is_accessor() => {}
                    Some(_) => d.has |= H_W,
                }
            }
            self.define_or_throw(o, k, d)?;
        }
        // Los nombres privados no se ven afectados.
        Ok(true)
    }
    pub(crate) fn this_obj(&mut self, a: &Args, what: &str) -> Res<ObjId> {
        match a.this.as_obj() {
            Some(o) => Ok(o),
            None => Err(self.type_err(&format!("{what} called on non-object"))),
        }
    }
}

pub(crate) fn return_this(_: &mut Runtime, a: Args) -> Res<Value> {
    Ok(a.this)
}

/// Con `window`, el global del realm es ese objeto (ver `window.rs`).
pub(crate) fn init(rt: &mut Runtime, window: Option<ObjId>) {
    // Todos los prototipos existen antes de poblarlos.
    let op = rt.heap.alloc_obj(Object { proto: ProtoRef::NONE, flags: oflags::EXTENSIBLE, ..Object::default() });
    rt.protos[P::Object as usize] = op;
    for i in 1..P::Temporal as usize {
        let proto = Value::obj(op);
        rt.protos[i] = rt.heap.alloc_obj(Object { proto: proto.into(), flags: oflags::EXTENSIBLE, ..Object::default() });
    }
    // Los de `Temporal` se crean cuando se usen.
    rt.protos[P::Temporal as usize..].fill(op);
    rt.global = rt.new_object();
    if let Some(window) = window {
        // Antes de poblarlo: nada llega a nombrar el objeto recien hecho.
        let fresh = rt.global;
        rt.vacate(window, fresh);
        rt.global = window;
    }
    rt.window = rt.global;
    function::init(rt);
    object::init(rt);
    error::init(rt);
    symbol::init(rt);
    iter::init(rt);
    crate::stdlib::iterator::init(rt);
    crate::stdlib::disposable::init(rt);
    array::init(rt);
    string::init(rt);
    number::init(rt);
    math::init(rt);
    crate::stdlib::math_precise::init(rt);
    json::init(rt);
    date::init(rt);
    regexp::init(rt);
    collections::init(rt);
    crate::stdlib::set_methods::init(rt);
    promise::init(rt);
    proxy::init(rt);
    reflect::init(rt);
    crate::buffers::init(rt);
    global::init(rt);
    crate::intl::init(rt);
    crate::temporal::init(rt);
}
