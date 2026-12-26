//! `StructuredSerialize` y `StructuredDeserialize` de HTML sobre los objetos del motor, sin
//! recursion: [`Runtime::structured_walk`] recorre un valor y entrega sus piezas en preorden a un
//! [`CloneSink`], y [`CloneBuilder`] las vuelve a montar en el realm activo. Lo que no es del
//! lenguaje (objetos del navegador, `SharedArrayBuffer`...) lo pone quien recibe las piezas.

use crate::buffers::typed::{KINDS, MAX_BUFFER};
use crate::builtins::symbol::symbol_descriptive;
use crate::heap::*;
use crate::object::*;
use crate::runtime::*;
use crate::value::*;
use std::collections::HashMap;

/// Una pieza. Las que abren un contenedor se cierran con `Close` (las vistas, con `ViewEnd`); cada
/// objeto cuenta, en orden de aparicion, para los `Ref` posteriores.
#[derive(Debug, Clone, Copy)]
pub enum CloneToken {
    /// undefined, null, booleano, numero, cadena o BigInt.
    Primitive(Value),
    /// El objeto que fue el numero `n`.
    Ref(u32),
    /// Un objeto ya hecho (los del anfitrion, al montar). Cuenta como uno.
    Made(Value),
    /// `Boolean`, `Number`, `String` o `BigInt`: su primitivo.
    Boxed(Value),
    Date(f64),
    RegExp {
        source: Value,
        flags: Value,
    },
    /// Un `ArrayBuffer`: sus bytes se copian de `object`. Con `max`, redimensionable.
    Buffer {
        object: Value,
        max: Option<usize>,
    },
    /// Una vista (`DataView` o el nombre del typed array): la siguen su buffer y `ViewEnd`.
    View(&'static str),
    /// Sin `length`, la vista sigue a su buffer redimensionable.
    ViewEnd {
        offset: usize,
        length: Option<usize>,
    },
    /// Siguen sus `n` entradas (clave y valor) y `Close`.
    Map(usize),
    /// Siguen sus `n` valores y `Close`.
    Set(usize),
    /// Un array de longitud `len`: siguen pares de clave (`Key` o `Index`) y valor, y `Close`.
    Array(u32),
    /// Como `Array`.
    Object,
    Key(Value),
    Index(u32),
    /// Con `cause`, la sigue su valor; siempre, `Close`.
    Error {
        name: &'static str,
        message: Value,
        stack: Value,
        cause: bool,
    },
    Close,
}

/// Quien recibe las piezas.
pub trait CloneSink {
    fn emit(&mut self, rt: &mut Runtime, token: CloneToken) -> Result<(), Value>;
    /// `v` es un simbolo, una funcion o un objeto que no es del lenguaje (de una interfaz del
    /// navegador, un proxy, un `SharedArrayBuffer`...): escribirlo o lanzar.
    fn platform(&mut self, rt: &mut Runtime, v: Value) -> Result<(), Value>;
    /// Si algun objeto corriente puede ser del anfitrion (los de su pagina suelen ser `Host` o
    /// `Proxy`, que ya van a [`Self::platform`]): entonces se pregunta por cada uno.
    fn claims_objects(&self) -> bool {
        false
    }
    /// `v`, un objeto corriente, es del anfitrion y va a [`Self::platform`].
    fn claims(&mut self, _rt: &mut Runtime, _v: Value) -> bool {
        false
    }
    /// El `DataCloneError` con ese mensaje.
    fn data_clone_error(&mut self, rt: &mut Runtime, message: &str) -> Value;
}

const ERROR_NAMES: [(&str, P); 7] = [
    ("Error", P::Error),
    ("EvalError", P::EvalError),
    ("RangeError", P::RangeError),
    ("ReferenceError", P::ReferenceError),
    ("SyntaxError", P::SyntaxError),
    ("TypeError", P::TypeError),
    ("URIError", P::UriError),
];

/// Lo que queda por hacer, el siguiente al final.
enum Todo {
    /// Las propiedades `at..end` de `src`, cuyas claves empiezan en `base`.
    Props {
        src: ObjId,
        base: usize,
        at: usize,
        end: usize,
    },
    /// Lo mismo con las entradas de un `Map` o un `Set`.
    Entries {
        base: usize,
        at: usize,
        end: usize,
    },
    ViewEnd {
        offset: usize,
        length: Option<usize>,
    },
    Value(Value),
    Close,
}

#[derive(Default)]
struct Walk {
    /// Numero de cada objeto visto.
    memo: HashMap<u32, u32>,
    objects: Vec<Value>,
    todo: Vec<Todo>,
    keys: Vec<PropKey>,
    values: Vec<Value>,
    /// Cuantos de `objects`, `keys` y `values` estan ya protegidos del recolector.
    pinned: [usize; 3],
}

impl Runtime {
    /// Recorre `v` como `StructuredSerialize` y entrega sus piezas a `sink`. Las claves enumerables
    /// de cada objeto se fijan antes de leer ninguna, y de cada una solo se comprueba despues que
    /// siga siendo propia. La profundidad y el numero de valores solo los limita la memoria.
    pub fn structured_walk(&mut self, v: Value, sink: &mut dyn CloneSink) -> Result<(), Value> {
        let base = self.tmp.len();
        self.keep(v);
        // Lo que el destino llame del motor mientras tanto no es una entrada nueva del anfitrion.
        self.native_depth += 1;
        let r = self.walk(v, sink);
        self.native_depth -= 1;
        self.tmp.truncate(base);
        r
    }

    fn walk(&mut self, root: Value, sink: &mut dyn CloneSink) -> Res<()> {
        let mut w = Walk::default();
        self.walk_value(&mut w, root, sink)?;
        while let Some(todo) = w.todo.pop() {
            self.work(16)?;
            match todo {
                Todo::Props { src, base, mut at, end } => loop {
                    if at == end {
                        w.keys.truncate(base);
                        w.pinned[1] = w.pinned[1].min(base);
                        sink.emit(self, CloneToken::Close)?;
                        break;
                    }
                    let k = w.keys[at];
                    at += 1;
                    let v = match self.own(src, k) {
                        // La quito un accesor anterior.
                        Own::None => continue,
                        Own::Data(v, _) if !v.is_empty() => v,
                        _ => {
                            self.walk_pin(&mut w);
                            self.get_o(src, k)?
                        }
                    };
                    let key = match k {
                        PropKey::Index(i) => CloneToken::Index(i),
                        PropKey::Str(s) => CloneToken::Key(Value::str(s)),
                        PropKey::Sym(_) => continue,
                    };
                    w.todo.push(Todo::Props { src, base, at, end });
                    sink.emit(self, key)?;
                    self.walk_value(&mut w, v, sink)?;
                    break;
                },
                Todo::Entries { base, at, end } => {
                    if at == end {
                        w.values.truncate(base);
                        w.pinned[2] = w.pinned[2].min(base);
                        sink.emit(self, CloneToken::Close)?;
                    } else {
                        let v = w.values[at];
                        w.todo.push(Todo::Entries { base, at: at + 1, end });
                        self.walk_value(&mut w, v, sink)?;
                    }
                }
                Todo::ViewEnd { offset, length } => sink.emit(self, CloneToken::ViewEnd { offset, length })?,
                Todo::Value(v) => self.walk_value(&mut w, v, sink)?,
                Todo::Close => sink.emit(self, CloneToken::Close)?,
            }
        }
        Ok(())
    }

    /// Antes de ejecutar codigo que pueda recolectar o borrar: protege lo visto y lo que queda por
    /// leer. Un recorrido sin accesores no llega a hacerlo.
    fn walk_pin(&mut self, w: &mut Walk) {
        self.tmp.extend_from_slice(&w.objects[w.pinned[0]..]);
        self.tmp.extend(w.keys[w.pinned[1]..].iter().filter_map(|k| if let PropKey::Str(s) = k { Some(Value::str(*s)) } else { None }));
        self.tmp.extend(w.values[w.pinned[2]..].iter().filter(|v| v.is_heap()));
        w.pinned = [w.objects.len(), w.keys.len(), w.values.len()];
    }

    /// Un valor: emite sus piezas y, si tiene mas dentro, lo apunta en `todo`.
    fn walk_value(&mut self, w: &mut Walk, v: Value, sink: &mut dyn CloneSink) -> Res<()> {
        let o = match v.v() {
            V::Obj(o) => o,
            V::Sym(_) => {
                self.walk_pin(w);
                return sink.platform(self, v);
            }
            _ => return sink.emit(self, CloneToken::Primitive(v)),
        };
        if let Some(&n) = w.memo.get(&o.0) {
            return sink.emit(self, CloneToken::Ref(n));
        }
        self.work(64)?;
        w.memo.insert(o.0, w.objects.len() as u32);
        w.objects.push(v);
        let class = match self.heap.obj(o).kind {
            Kind::Host(..) => "Host",
            _ => self.builtin_class(v).unwrap_or("Other"),
        };
        match class {
            "Object" | "Array" => {
                if class == "Object" && sink.claims_objects() {
                    self.walk_pin(w);
                    if sink.claims(self, v) {
                        return sink.platform(self, v);
                    }
                }
                let head = if class == "Array" { CloneToken::Array(self.heap.obj(o).len) } else { CloneToken::Object };
                sink.emit(self, head)?;
                let base = w.keys.len();
                let keys = self.ordinary_keys(o, true, false, true);
                w.keys.extend(keys);
                w.todo.push(Todo::Props { src: o, base, at: base, end: w.keys.len() });
                Ok(())
            }
            "Boolean" | "Number" | "String" | "BigInt" => {
                let Kind::Prim(p) = &self.heap.obj(o).kind else { return Ok(()) };
                let p = *p;
                sink.emit(self, CloneToken::Boxed(p))
            }
            "Date" => {
                let Kind::Date(t) = self.heap.obj(o).kind else { return Ok(()) };
                sink.emit(self, CloneToken::Date(t))
            }
            "RegExp" => {
                let Kind::RegExp(d) = &self.heap.obj(o).kind else { return Ok(()) };
                let (source, flags) = (Value::str(d.source), Value::str(d.flags));
                sink.emit(self, CloneToken::RegExp { source, flags })
            }
            "ArrayBuffer" => {
                let Kind::Buffer(d) = &self.heap.obj(o).kind else { return Ok(()) };
                let (max, detached) = (d.max, d.detached);
                if detached {
                    return Err(sink.data_clone_error(self, "An ArrayBuffer is detached and could not be cloned."));
                }
                sink.emit(self, CloneToken::Buffer { object: v, max })
            }
            "TypedArray" | "DataView" => {
                let (Kind::Typed(t) | Kind::DataView(t)) = &self.heap.obj(o).kind else { return Ok(()) };
                let t = **t;
                let Some(n) = self.view_len(&t) else {
                    return Err(sink.data_clone_error(self, "An ArrayBufferView is out of bounds and could not be cloned."));
                };
                let name = match class {
                    "DataView" => "DataView",
                    _ => KINDS.iter().find(|k| k.0 == t.kind).map_or("Uint8Array", |k| k.2),
                };
                sink.emit(self, CloneToken::View(name))?;
                w.todo.push(Todo::ViewEnd { offset: t.offset, length: (!t.tracking()).then_some(n) });
                self.walk_value(w, Value::obj(t.buffer), sink)
            }
            "Map" | "Set" => {
                let base = w.values.len();
                let map = class == "Map";
                let (Kind::Map(d) | Kind::Set(d)) = &self.heap.obj(o).kind else { return Ok(()) };
                for &(k, x) in d.entries.iter().filter(|e| !e.0.is_empty()) {
                    w.values.push(k);
                    if map {
                        w.values.push(x);
                    }
                }
                let n = w.values.len() - base;
                sink.emit(self, if map { CloneToken::Map(n / 2) } else { CloneToken::Set(n) })?;
                w.todo.push(Todo::Entries { base, at: base, end: w.values.len() });
                Ok(())
            }
            "Error" => {
                self.walk_pin(w);
                self.walk_error(w, o, sink)
            }
            _ => {
                self.walk_pin(w);
                sink.platform(self, v)
            }
        }
    }

    /// El nombre (con `Get`), el mensaje (dato propio), la pila y la causa de un error.
    fn walk_error(&mut self, w: &mut Walk, o: ObjId, sink: &mut dyn CloneSink) -> Res<()> {
        let k = self.key("name");
        let name = self.get_o(o, k)?;
        let name = match name.as_str() {
            Some(s) => {
                let s = self.s(s).to_units();
                ERROR_NAMES.iter().find(|e| e.0.encode_utf16().eq(s.iter().copied())).map_or("Error", |e| e.0)
            }
            None => "Error",
        };
        let message = match self.own(o, atom::MESSAGE) {
            Own::Data(m, _) => self.to_string(m)?,
            _ => Value::UNDEFINED,
        };
        self.keep(message);
        let k = self.key("stack");
        let stack = match self.own(o, k) {
            Own::Data(s, _) => self.to_string(s)?,
            Own::Acc(g, ..) if self.is_stack_getter(g) => self.call(g, Value::obj(o), &[])?,
            _ => Value::UNDEFINED,
        };
        // Como `String(pila)`: un simbolo se describe.
        let stack = match stack.v() {
            V::Undef => stack,
            V::Sym(s) => symbol_descriptive(self, s)?,
            _ => self.to_string(stack)?,
        };
        self.keep(stack);
        let k = self.key("cause");
        let cause = match self.own(o, k) {
            Own::Data(c, _) => Some(c),
            _ => None,
        };
        sink.emit(self, CloneToken::Error { name, message, stack, cause: cause.is_some() })?;
        w.todo.push(Todo::Close);
        if let Some(c) = cause {
            self.keep(c);
            w.todo.push(Todo::Value(c));
        }
        Ok(())
    }
}

/// Un contenedor a medio llenar.
enum Open {
    /// Objeto o array, y la clave del valor que viene.
    Props(ObjId, Option<PropKey>),
    Map(ObjId, Option<Value>),
    Set(ObjId),
    /// Su numero, su tipo y su buffer cuando llegue.
    View(usize, &'static str, Value),
    Error(ObjId),
}

/// Monta un valor a partir de sus piezas (`StructuredDeserialize`) en el realm activo. No se fia de
/// ellas: unas que no encajen son un error. Ver [`Runtime::structured_build`].
#[derive(Default)]
pub struct CloneBuilder {
    made: Vec<Value>,
    open: Vec<Open>,
    result: Option<Value>,
}

impl Runtime {
    /// Deja a `f` montar un valor y lo entrega, como el resultado de una llamada. Todo lo que se
    /// cree dentro, aunque se ejecute codigo por medio, sigue vivo hasta que `f` acaba.
    pub fn structured_build(&mut self, f: impl FnOnce(&mut Runtime, &mut CloneBuilder) -> Result<(), Value>) -> Result<Value, Value> {
        let mark = self.tmp.len();
        let mut b = CloneBuilder::default();
        self.held += 1;
        let r = f(self, &mut b).and_then(|()| match b.result.take() {
            Some(v) if b.open.is_empty() => Ok(v),
            _ => Err(self.malformed()),
        });
        self.held -= 1;
        self.tmp.truncate(mark);
        let (Ok(v) | Err(v)) = r;
        self.keep(v);
        r
    }
}

impl CloneBuilder {
    /// Anade una pieza. Como [`Runtime::call_raw`], para usar desde el anfitrion.
    pub fn emit(&mut self, rt: &mut Runtime, token: CloneToken) -> Result<(), Value> {
        rt.work(32)?;
        match token {
            CloneToken::Primitive(v) if !v.is_object() => self.attach(rt, v),
            CloneToken::Ref(n) => match self.made.get(n as usize) {
                Some(&v) if !v.is_undefined() => self.attach(rt, v),
                _ => Err(rt.malformed()),
            },
            CloneToken::Made(v) => {
                if v.is_object() {
                    self.made.push(v);
                }
                self.attach(rt, v)
            }
            CloneToken::Boxed(p) => {
                if p.is_object() || p.is_nullish() {
                    return Err(rt.malformed());
                }
                let o = Value::obj(rt.to_object(p)?);
                self.whole(rt, o)
            }
            CloneToken::Date(t) => {
                let o = Value::obj(rt.new_obj(P::Date, Kind::Date(t)));
                self.whole(rt, o)
            }
            CloneToken::RegExp { source, flags } => {
                let (Some(source), Some(flags)) = (source.as_str(), flags.as_str()) else { return Err(rt.malformed()) };
                let proto = Value::obj(rt.proto(P::RegExp));
                let o = rt.regexp_alloc(proto, source, flags)?;
                self.whole(rt, o)
            }
            CloneToken::Buffer { object, max } => {
                let o = rt.clone_buffer(object, max)?;
                self.whole(rt, o)
            }
            CloneToken::View(name) => {
                let slot = self.made.len();
                self.made.push(Value::UNDEFINED);
                self.open.push(Open::View(slot, name, Value::UNDEFINED));
                Ok(())
            }
            CloneToken::ViewEnd { offset, length } => {
                let Some(Open::View(slot, name, buffer)) = self.open.pop() else { return Err(rt.malformed()) };
                let o = rt.clone_view(name, buffer, offset, length)?;
                self.made[slot] = o;
                self.attach(rt, o)
            }
            CloneToken::Map(_) => {
                let o = rt.new_obj(P::Map, Kind::Map(Box::default()));
                self.whole(rt, Value::obj(o))?;
                self.open.push(Open::Map(o, None));
                Ok(())
            }
            CloneToken::Set(_) => {
                let o = rt.new_obj(P::Set, Kind::Set(Box::default()));
                self.whole(rt, Value::obj(o))?;
                self.open.push(Open::Set(o));
                Ok(())
            }
            CloneToken::Array(len) => {
                let o = rt.array_with_len(f64::from(len))?;
                self.whole(rt, Value::obj(o))?;
                self.open.push(Open::Props(o, None));
                Ok(())
            }
            CloneToken::Object => {
                let o = rt.new_object();
                self.whole(rt, Value::obj(o))?;
                self.open.push(Open::Props(o, None));
                Ok(())
            }
            CloneToken::Key(k) => {
                let Some(s) = k.as_str() else { return Err(rt.malformed()) };
                let k = rt.str_key(s);
                if let PropKey::Str(s) = k {
                    rt.keep(Value::str(s));
                }
                self.key(rt, k)
            }
            CloneToken::Index(i) => {
                let k = rt.index_key(i as usize);
                self.key(rt, k)
            }
            CloneToken::Error { name, message, stack, .. } => {
                if !(message.is_undefined() || message.as_str().is_some()) || !(stack.is_undefined() || stack.as_str().is_some()) {
                    return Err(rt.malformed());
                }
                let proto = ERROR_NAMES.iter().find(|e| e.0 == name).map_or(P::Error, |e| e.1);
                let o = rt.new_obj(proto, Kind::Error);
                self.whole(rt, Value::obj(o))?;
                rt.add_stack(o);
                if !message.is_undefined() {
                    rt.heap.add_prop(o, atom::MESSAGE, A_WC, message);
                }
                rt.capture_stack(o);
                if !stack.is_undefined() {
                    rt.set_stack(o, stack);
                }
                self.open.push(Open::Error(o));
                Ok(())
            }
            CloneToken::Close => match self.open.pop() {
                Some(Open::Props(_, None) | Open::Map(_, None) | Open::Set(_) | Open::Error(_)) => Ok(()),
                _ => Err(rt.malformed()),
            },
            CloneToken::Primitive(_) => Err(rt.malformed()),
        }
    }

    /// Un objeto nuevo: con numero y ya en su sitio (lo que lleve dentro va llegando despues).
    fn whole(&mut self, rt: &mut Runtime, v: Value) -> Res<()> {
        self.made.push(v);
        self.attach(rt, v)
    }

    fn key(&mut self, rt: &mut Runtime, k: PropKey) -> Res<()> {
        match self.open.last_mut() {
            Some(Open::Props(_, key @ None)) => {
                *key = Some(k);
                Ok(())
            }
            _ => Err(rt.malformed()),
        }
    }

    /// Pone `v` donde toca: en el contenedor abierto o como resultado.
    fn attach(&mut self, rt: &mut Runtime, v: Value) -> Res<()> {
        match self.open.last_mut() {
            None if self.result.is_none() => {
                self.result = Some(v);
                Ok(())
            }
            Some(Open::Props(o, key)) => match key.take() {
                // `CreateDataProperty`: ni setters heredados ni `__proto__`.
                Some(k) => rt.create_data(*o, k, v),
                None => Err(rt.malformed()),
            },
            Some(Open::Map(o, key)) => match key.take() {
                Some(k) => rt.map_set(*o, k, v),
                None => {
                    *key = Some(v);
                    Ok(())
                }
            },
            Some(Open::Set(o)) => rt.map_set(*o, v, v),
            Some(Open::View(_, _, buffer)) => {
                *buffer = v;
                Ok(())
            }
            Some(Open::Error(o)) => {
                let o = *o;
                let k = rt.key("cause");
                rt.def(o, k, v, A_WC);
                Ok(())
            }
            None => Err(rt.malformed()),
        }
    }
}

impl Runtime {
    fn malformed(&mut self) -> Value {
        self.type_err("Malformed message.")
    }

    /// Un `ArrayBuffer` nuevo con los bytes de `source`.
    fn clone_buffer(&mut self, source: Value, max: Option<usize>) -> Res<Value> {
        let found = source.as_obj().and_then(|o| self.buf(o).filter(|d| !d.detached && d.shared.is_none()).map(|d| (o, d.len())));
        let Some((o, len)) = found else { return Err(self.malformed()) };
        if !self.heap.fits(len) {
            return Err(self.range_err("Array buffer allocation failed"));
        }
        let bytes = self.buf(o).map_or_else(Vec::new, |d| d.data.to_vec());
        if max.is_some_and(|m| m > MAX_BUFFER || m < bytes.len()) {
            return Err(self.range_err("Array buffer allocation failed"));
        }
        let proto = Value::obj(self.proto(P::ArrayBuffer));
        let b = self.buffer_owning(bytes, proto)?;
        if let Kind::Buffer(d) = &mut self.heap.obj_mut(b).kind {
            d.max = max;
        }
        Ok(Value::obj(b))
    }

    /// Una vista sobre `buffer`, comprobada como la comprueba su constructor.
    fn clone_view(&mut self, name: &str, buffer: Value, offset: usize, length: Option<usize>) -> Res<Value> {
        let found = if name == "DataView" { None } else { KINDS.iter().find(|k| k.2 == name) };
        if found.is_none() && name != "DataView" {
            return Err(self.malformed());
        }
        let kind = found.map_or(TKind::U8, |k| k.0);
        let Some(b) = buffer.as_obj() else { return Err(self.malformed()) };
        let Some((blen, resizable)) = self.buf(b).filter(|d| !d.detached).map(|d| (d.len(), d.max.is_some())) else { return Err(self.malformed()) };
        let size = kind.size();
        let end = length.map_or(Some(offset), |n| n.checked_mul(size).and_then(|n| n.checked_add(offset)));
        // Sin longitud solo sobre un buffer redimensionable o si acaba justo.
        let fits = end.is_some_and(|e| e <= blen) && offset.is_multiple_of(size) && (length.is_some() || resizable);
        if !fits {
            return Err(self.malformed());
        }
        let data = self.view_data(b, offset, length, kind);
        let (proto, k) = match found {
            Some(f) => (f.1, Kind::Typed(Box::new(data))),
            None => (P::DataView, Kind::DataView(Box::new(data))),
        };
        Ok(Value::obj(self.new_obj(proto, k)))
    }
}
