//! El clonado estructurado del navegador sobre el recorrido del motor
//! ([`Runtime::structured_walk`] y [`Runtime::structured_build`]): escribir y leer los [`Item`]s de
//! un mensaje, y copiar un valor dentro del mismo realm (`structuredClone`) sin pasar por ellos. De
//! aqui son los objetos de las interfaces del navegador; el formato de los mensajes no cambia.
//!
//! Etiquetas (`Item::Num`, seguida de su contenido): 0 undefined, 1 null, 2 true, 3 false, 4 numero,
//! 5 cadena, 6 BigInt, 7 referencia a un objeto ya visto (por orden de aparicion), 8-11 `Boolean`,
//! `Number`, `String` y `BigInt`, 12 `Date`, 13 `RegExp`, 14 `ArrayBuffer` (25 transferido; 29 y
//! 30, los redimensionables), 15 typed array, 16 `DataView`, 17 `Map`, 18 `Set`, 19 `Error` (35 con
//! `cause`), 20 array, 21 objeto, 22 objeto del navegador (26 transferido), 27 `SharedArrayBuffer`,
//! 28 WebAssembly, 31 puerto de un flujo, 32 `DOMException`, 33 flujo, 34 `QuotaExceededError`.

use crate::bind::{call, get};
use crate::cx::{Cx, Res};
use crate::exc::dom_err;
use crate::worker::{HostItem, Item, MAX_MESSAGE_BYTES};
use sillar_js::{CloneBuilder, CloneSink, CloneToken, Rooted, Runtime, Value, ValueType};
use std::collections::HashSet;

const MALFORMED: &str = "Malformed message.";
const TOO_LARGE: &str = "The message is too large.";
const NOT_CLONED: &str = "The object could not be cloned.";

/// Lo que se nombra en los errores de clonado: lo que antepone el miembro que clona
/// (`Failed to execute 'x' on 'Y': `) y como llama Chrome al valor.
struct Refusal {
    prefix: String,
}

impl Refusal {
    fn error(&self, cx: &Cx, rt: &mut Runtime, message: &str) -> Value {
        dom_err(cx, rt, "DataCloneError", &format!("{}{message}", self.prefix))
    }
    fn value(&self, cx: &Cx, rt: &mut Runtime, v: Value) -> Value {
        let subject = cx.misc(rt, "subject");
        match call(cx, rt, subject, Value::UNDEFINED, &[v]) {
            Ok(s) => {
                let s = rt.value_to_string(s).unwrap_or_default();
                self.error(cx, rt, &format!("{s} could not be cloned."))
            }
            Err(e) => e,
        }
    }
}

/// Un objeto del navegador que se convierte despues de recorrer todo el valor: asi un fallo a medias
/// no deja nada transferido.
enum Later {
    Host {
        transferred: bool,
    },
    /// Los bytes de un `ArrayBuffer` transferido, que se separa al final.
    Moved,
    Shared,
}

/// Escribe las piezas de un recorrido como `Item`s.
struct Writer<'a> {
    cx: &'a Cx,
    no: Refusal,
    items: Vec<Item>,
    bytes: usize,
    /// Por contenedor abierto, donde va su numero de claves, si lo lleva.
    open: Vec<Option<(usize, u32)>>,
    /// La lista de transferencia, los de ella que han aparecido y los que son flujos.
    transfer: Vec<Value>,
    listed: HashSet<Value>,
    seen: HashSet<Value>,
    streams: HashSet<Value>,
    streams_api: Value,
    later: Vec<(usize, Later, Rooted)>,
}

impl Writer<'_> {
    fn push(&mut self, rt: &mut Runtime, item: Item) -> Result<(), Value> {
        self.bytes += item.size();
        if self.bytes > MAX_MESSAGE_BYTES {
            return Err(dom_err(self.cx, rt, "DataCloneError", TOO_LARGE));
        }
        self.items.push(item);
        Ok(())
    }
    fn tag(&mut self, rt: &mut Runtime, t: u32) -> Result<(), Value> {
        self.push(rt, Item::Num(f64::from(t)))
    }
    fn number(&mut self, rt: &mut Runtime, n: usize) -> Result<(), Value> {
        self.push(rt, Item::Num(n as f64))
    }
    /// Una cadena o un BigInt, por sus unidades.
    fn text(&mut self, rt: &mut Runtime, v: Value) -> Result<(), Value> {
        let s = rt.value_to_utf16(v).map_err(|e| self.cx.jerr(e))?;
        self.push(rt, Item::Str(s))
    }
    fn optional_text(&mut self, rt: &mut Runtime, v: Value) -> Result<(), Value> {
        if v.is_undefined() { self.push(rt, Item::Undef) } else { self.text(rt, v) }
    }
    fn primitive(&mut self, rt: &mut Runtime, v: Value) -> Result<(), Value> {
        match rt.type_of(v) {
            ValueType::Undefined => self.tag(rt, 0),
            ValueType::Null => self.tag(rt, 1),
            ValueType::Boolean => self.tag(rt, if v == Value::TRUE { 2 } else { 3 }),
            ValueType::Number => {
                self.tag(rt, 4)?;
                self.push(rt, Item::Num(v.as_number().unwrap_or(f64::NAN)))
            }
            ValueType::String => {
                self.tag(rt, 5)?;
                self.text(rt, v)
            }
            _ => {
                self.tag(rt, 6)?;
                self.text(rt, v)
            }
        }
    }
    fn later(&mut self, rt: &mut Runtime, what: Later, v: Value) -> Result<(), Value> {
        let root = rt.root(v);
        self.later.push((self.items.len(), what, root));
        let placeholder = match self.later.last() {
            Some((_, Later::Moved, _)) => Item::Bytes(Vec::new()),
            _ => Item::Undef,
        };
        self.push(rt, placeholder)
    }
    fn host(&mut self, rt: &mut Runtime, v: Value, transferred: bool) -> Result<(), Value> {
        self.tag(rt, if transferred { 26 } else { 22 })?;
        self.later(rt, Later::Host { transferred }, v)
    }
    /// Cuenta una clave del contenedor abierto.
    fn count(&mut self) {
        if let Some(Some((_, n))) = self.open.last_mut() {
            *n += 1;
        }
    }
}

impl CloneSink for Writer<'_> {
    fn emit(&mut self, rt: &mut Runtime, token: CloneToken) -> Result<(), Value> {
        match token {
            CloneToken::Primitive(v) => self.primitive(rt, v),
            CloneToken::Ref(n) => {
                self.tag(rt, 7)?;
                self.number(rt, n as usize)
            }
            CloneToken::Made(_) => Err(self.no.error(self.cx, rt, NOT_CLONED)),
            CloneToken::Boxed(p) => match rt.type_of(p) {
                ValueType::Boolean => {
                    self.tag(rt, 8)?;
                    self.push(rt, Item::Bool(p == Value::TRUE))
                }
                ValueType::Number => {
                    self.tag(rt, 9)?;
                    self.push(rt, Item::Num(p.as_number().unwrap_or(f64::NAN)))
                }
                ValueType::String => {
                    self.tag(rt, 10)?;
                    self.text(rt, p)
                }
                _ => {
                    self.tag(rt, 11)?;
                    self.text(rt, p)
                }
            },
            CloneToken::Date(t) => {
                self.tag(rt, 12)?;
                self.push(rt, Item::Num(t))
            }
            CloneToken::RegExp { source, flags } => {
                self.tag(rt, 13)?;
                self.text(rt, source)?;
                self.text(rt, flags)
            }
            CloneToken::Buffer { object, max } => {
                if self.listed.contains(&object) {
                    self.tag(rt, if max.is_some() { 30 } else { 25 })?;
                    self.later(rt, Later::Moved, object)?;
                } else {
                    self.tag(rt, if max.is_some() { 29 } else { 14 })?;
                    let Some(b) = rt.buffer_bytes(object) else {
                        return Err(dom_err(self.cx, rt, "DataCloneError", "An ArrayBuffer is detached and could not be cloned."));
                    };
                    let b = b.to_vec();
                    self.push(rt, Item::Bytes(b))?;
                }
                match max {
                    Some(m) => self.number(rt, m),
                    None => Ok(()),
                }
            }
            CloneToken::View(name) => {
                if name == "DataView" {
                    self.tag(rt, 16)
                } else {
                    self.tag(rt, 15)?;
                    self.push(rt, Item::Str(name.encode_utf16().collect()))
                }
            }
            CloneToken::ViewEnd { offset, length } => {
                self.number(rt, offset)?;
                match length {
                    Some(n) => self.number(rt, n),
                    None => self.push(rt, Item::Undef),
                }
            }
            CloneToken::Map(n) | CloneToken::Set(n) => {
                self.tag(rt, if matches!(token, CloneToken::Map(_)) { 17 } else { 18 })?;
                self.number(rt, n)?;
                self.open.push(None);
                Ok(())
            }
            CloneToken::Array(_) | CloneToken::Object => {
                if let CloneToken::Array(len) = token {
                    self.tag(rt, 20)?;
                    self.number(rt, len as usize)?;
                } else {
                    self.tag(rt, 21)?;
                }
                self.open.push(Some((self.items.len(), 0)));
                self.number(rt, 0)
            }
            CloneToken::Key(k) => {
                self.count();
                self.text(rt, k)
            }
            CloneToken::Index(i) => {
                self.count();
                self.push(rt, Item::Str(i.to_string().encode_utf16().collect()))
            }
            CloneToken::Error { name, message, stack, cause } => {
                // La etiqueta 19 es la de los errores sin causa, como se guardaron siempre.
                self.tag(rt, if cause { 35 } else { 19 })?;
                self.push(rt, Item::Str(name.encode_utf16().collect()))?;
                self.optional_text(rt, message)?;
                self.optional_text(rt, stack)?;
                self.open.push(None);
                Ok(())
            }
            CloneToken::Close => {
                if let Some(Some((at, n))) = self.open.pop() {
                    self.items[at] = Item::Num(f64::from(n));
                }
                Ok(())
            }
        }
    }

    fn claims_objects(&self) -> bool {
        !self.streams.is_empty()
    }
    fn claims(&mut self, _rt: &mut Runtime, v: Value) -> bool {
        self.streams.contains(&v)
    }

    fn data_clone_error(&mut self, rt: &mut Runtime, message: &str) -> Value {
        self.no.error(self.cx, rt, message)
    }

    fn platform(&mut self, rt: &mut Runtime, v: Value) -> Result<(), Value> {
        let cx = self.cx;
        if matches!(rt.type_of(v), ValueType::Symbol | ValueType::Function) {
            return Err(self.no.value(cx, rt, v));
        }
        if self.listed.contains(&v) {
            self.seen.insert(v);
        }
        // Un flujo viaja como su forma y sus puertos (31: puerto que no sale en `event.ports`).
        if self.streams.contains(&v) {
            let export = get(cx, rt, self.streams_api, "export")?;
            let r = call(cx, rt, export, self.streams_api, &[v])?;
            let keep = rt.root(r);
            let n = get(cx, rt, r, "length")?.as_number().unwrap_or(0.0) as u32;
            self.tag(rt, 33)?;
            for i in 0..n {
                let x = rt.get_index(r, i).map_err(|e| cx.jerr(e))?;
                if i == 0 {
                    let kind = x.as_number().unwrap_or(0.0);
                    self.push(rt, Item::Num(kind))?;
                } else {
                    self.tag(rt, 31)?;
                    self.later(rt, Later::Host { transferred: true }, x)?;
                }
            }
            drop(keep);
            return Ok(());
        }
        // Un `DOMException` viaja con los datos que guarda, no con lo que digan sus propiedades.
        if let Some((name, message, quota)) = crate::exc::any_data(&cx.self_rc(), rt, v)? {
            let text = |s: &str| Item::Str(s.encode_utf16().collect());
            return match quota {
                Some(q) => {
                    self.tag(rt, 34)?;
                    self.push(rt, text(&message))?;
                    for n in q {
                        self.push(rt, n.map_or(Item::Null, Item::Num))?;
                    }
                    Ok(())
                }
                None => {
                    self.tag(rt, 32)?;
                    self.push(rt, text(&name))?;
                    self.push(rt, text(&message))
                }
            };
        }
        let kind = crate::worker::kind_of(cx, rt, v);
        if kind > 0 {
            let transferred = self.listed.contains(&v);
            if (kind == 2 || kind == 5) && !transferred {
                return Err(self.no.error(cx, rt, "An object could not be cloned because it was not transferred."));
            }
            return self.host(rt, v, transferred);
        }
        if kind == 0 {
            match rt.builtin_class(v) {
                // La misma memoria (dentro del grupo de agentes).
                Some("SharedArrayBuffer") => {
                    self.tag(rt, 27)?;
                    return self.later(rt, Later::Shared, v);
                }
                // De una interfaz del navegador hecha en JS: `DOMPoint` y `DOMMatrix`, y las de
                // WebAssembly que se pueden enviar.
                Some("Platform") => {
                    if crate::geometry::is_geometry(cx, rt, v)? {
                        return self.host(rt, v, false);
                    }
                    if let Some(w) = crate::worker::wasm_export(cx, rt, v)? {
                        self.tag(rt, 28)?;
                        return self.push(rt, Item::Host(HostItem::Wasm(w)));
                    }
                }
                _ => {}
            }
        }
        Err(self.no.value(cx, rt, v))
    }
}

/// Serializa `v` con su lista de transferencia. Los `ArrayBuffer` transferidos quedan separados.
pub(crate) fn write(cx: &Cx, rt: &mut Runtime, v: Value, transfer: Value) -> Res<Vec<Item>> {
    let prefix = crate::cx::member_prefix(rt);
    let streams_api = cx.misc(rt, "streamTransfer");
    let mut w = Writer {
        cx,
        no: Refusal { prefix },
        items: Vec::new(),
        bytes: 0,
        open: Vec::new(),
        transfer: Vec::new(),
        listed: HashSet::new(),
        seen: HashSet::new(),
        streams: HashSet::new(),
        streams_api,
        later: Vec::new(),
    };
    // La lista se comprueba antes de leer nada del valor. Comprobarla ejecuta codigo de la pagina
    // (se recorre como iterable): el valor se sujeta antes.
    let held = rt.root(v);
    let mut lists = None;
    if !transfer.is_undefined() && !transfer.is_null() {
        let check = cx.misc(rt, "wCheck");
        let prefix = rt.string(&w.no.prefix)?;
        let r = call(cx, rt, check, Value::UNDEFINED, &[transfer, streams_api, prefix])?;
        lists = Some(rt.root(r));
        for (i, streams) in [(0, false), (1, true)] {
            let list = rt.get_index(r, i).map_err(|e| cx.jerr(e))?;
            let n = get(cx, rt, list, "length")?.as_number().unwrap_or(0.0) as u32;
            for i in 0..n {
                let t = rt.get_index(list, i).map_err(|e| cx.jerr(e))?;
                if streams {
                    w.streams.insert(t);
                } else {
                    w.transfer.push(t);
                    w.listed.insert(t);
                }
            }
        }
    }
    rt.structured_walk(v, &mut w)?;
    // Los objetos transferidos que no estan en el valor viajan igual (`event.ports`).
    for i in 0..w.transfer.len() {
        let t = w.transfer[i];
        if rt.builtin_class(t) != Some("ArrayBuffer") && !w.seen.contains(&t) && !w.streams.contains(&t) {
            w.host(rt, t, true)?;
        }
    }
    let Writer { mut items, mut bytes, later, transfer, .. } = w;
    let mut moved = Vec::new();
    for (at, what, root) in later {
        let x = root.get(rt);
        let item = match what {
            Later::Host { transferred } => Item::Host(crate::worker::host_item(cx, rt, x, transferred)?),
            Later::Shared if !cx.page.borrow().cross_origin_isolated => return Err(crate::worker::not_isolated(cx, rt)),
            Later::Shared => match rt.shared_memory_of(x) {
                Some(m) => Item::Host(HostItem::SharedBuffer(m)),
                None => return Err(dom_err(cx, rt, "DataCloneError", NOT_CLONED)),
            },
            Later::Moved => {
                if rt.buffer_bytes(x).is_none() {
                    return Err(dom_err(cx, rt, "DataCloneError", "An ArrayBuffer is detached and could not be transferred."));
                }
                moved.push((at, root));
                continue;
            }
        };
        bytes += item.size();
        if bytes > MAX_MESSAGE_BYTES {
            return Err(dom_err(cx, rt, "DataCloneError", TOO_LARGE));
        }
        items[at] = item;
    }
    // La memoria de WebAssembly no se puede transferir (no es separable): se comprueba toda la lista
    // antes de separar nada.
    if transfer.iter().any(|&t| rt.is_wasm_memory_buffer(t)) {
        return Err(dom_err(cx, rt, "DataCloneError", "An ArrayBuffer is not detachable and could not be transferred."));
    }
    // Todo ha ido bien: ahora se separan los transferidos (sin copiar sus bytes).
    for (at, root) in moved {
        let x = root.get(rt);
        items[at] = Item::Bytes(rt.detach_array_buffer(x).unwrap_or_default());
    }
    for t in transfer {
        rt.detach_array_buffer(t);
    }
    drop((held, lists));
    Ok(items)
}

/// Un contenedor del que quedan piezas por leer.
enum Need {
    /// Los valores de un `Map` o un `Set`.
    Values(usize),
    /// Las propiedades de un objeto o un array.
    Pairs(usize),
    /// El buffer de una vista y, despues, su posicion y longitud.
    ViewBuffer,
    ViewEnd,
    /// La causa de un error y, despues, su cierre.
    Cause,
    Close,
}

/// Lee los `Item`s de un mensaje. Llegan de otro proceso o del disco: cada uno se comprueba, la
/// profundidad no usa la pila y nada se reserva por lo que declaren.
struct Reader<'a> {
    cx: &'a Cx,
    items: std::vec::IntoIter<Item>,
    at: usize,
    /// Los objetos ya hechos de los `Item::Host`, con su posicion, y cuantos se han gastado.
    made: Vec<(usize, Rooted)>,
    used: usize,
    open: Vec<Need>,
}

impl Reader<'_> {
    fn bad(&self, rt: &mut Runtime) -> Value {
        dom_err(self.cx, rt, "DataCloneError", MALFORMED)
    }
    fn next(&mut self, rt: &mut Runtime) -> Res<Item> {
        match self.items.next() {
            Some(it) => {
                self.at += 1;
                Ok(it)
            }
            None => Err(self.bad(rt)),
        }
    }
    fn num(&mut self, rt: &mut Runtime) -> Res<f64> {
        match self.next(rt)? {
            Item::Num(n) => Ok(n),
            _ => Err(self.bad(rt)),
        }
    }
    /// Un entero no negativo exacto.
    fn count(&mut self, rt: &mut Runtime) -> Res<usize> {
        let n = self.num(rt)?;
        if n >= 0.0 && n.fract() == 0.0 && n <= f64::from(u32::MAX) { Ok(n as usize) } else { Err(self.bad(rt)) }
    }
    fn units(&mut self, rt: &mut Runtime) -> Res<Vec<u16>> {
        match self.next(rt)? {
            Item::Str(s) => Ok(s),
            _ => Err(self.bad(rt)),
        }
    }
    fn string(&mut self, rt: &mut Runtime) -> Res<Value> {
        let s = self.units(rt)?;
        rt.string_utf16(&s).map_err(|e| self.cx.jerr(e))
    }
    fn optional_string(&mut self, rt: &mut Runtime) -> Res<Value> {
        match self.next(rt)? {
            Item::Undef => Ok(Value::UNDEFINED),
            Item::Str(s) => rt.string_utf16(&s).map_err(|e| self.cx.jerr(e)),
            _ => Err(self.bad(rt)),
        }
    }
    fn boolean(&mut self, rt: &mut Runtime) -> Res<Value> {
        match self.next(rt)? {
            Item::Bool(b) => Ok(Value::boolean(b)),
            _ => Err(self.bad(rt)),
        }
    }
    /// El objeto del navegador de la pieza que viene.
    fn host(&mut self, rt: &mut Runtime) -> Res<Value> {
        let at = self.at;
        self.next(rt)?;
        while self.made.get(self.used).is_some_and(|m| m.0 < at) {
            self.used += 1;
        }
        match self.made.get(self.used) {
            Some(m) if m.0 == at => {
                self.used += 1;
                Ok(m.1.get(rt))
            }
            _ => Err(self.bad(rt)),
        }
    }
    fn bytes(&mut self, rt: &mut Runtime) -> Res<Value> {
        match self.next(rt)? {
            Item::Bytes(b) => rt.array_buffer_from_vec(b).map_err(|e| self.cx.jerr(e)),
            _ => Err(self.bad(rt)),
        }
    }
    fn helper(&self, rt: &mut Runtime, name: &str, args: &[Value]) -> Res<Value> {
        let h = self.cx.misc(rt, "wMake");
        let f = get(self.cx, rt, h, name)?;
        call(self.cx, rt, f, Value::UNDEFINED, args)
    }

    fn run(&mut self, rt: &mut Runtime, b: &mut CloneBuilder) -> Res<()> {
        self.value(rt, b)?;
        while let Some(need) = self.open.pop() {
            match need {
                Need::Values(0) | Need::Pairs(0) | Need::Close => b.emit(rt, CloneToken::Close)?,
                Need::Values(n) => {
                    self.open.push(Need::Values(n - 1));
                    self.value(rt, b)?;
                }
                Need::Pairs(n) => {
                    self.open.push(Need::Pairs(n - 1));
                    let k = self.string(rt)?;
                    b.emit(rt, CloneToken::Key(k))?;
                    self.value(rt, b)?;
                }
                Need::ViewBuffer => {
                    self.open.push(Need::ViewEnd);
                    self.value(rt, b)?;
                }
                Need::ViewEnd => {
                    let offset = self.count(rt)?;
                    let length = match self.next(rt)? {
                        Item::Undef => None,
                        Item::Num(n) if n >= 0.0 && n.fract() == 0.0 && n <= f64::from(u32::MAX) => Some(n as usize),
                        _ => return Err(self.bad(rt)),
                    };
                    b.emit(rt, CloneToken::ViewEnd { offset, length })?;
                }
                Need::Cause => {
                    self.open.push(Need::Close);
                    self.value(rt, b)?;
                }
            }
        }
        // Detras solo van los objetos transferidos que no estaban en el valor.
        Ok(())
    }

    /// Un valor: entrega sus piezas y apunta en `open` lo que le quede.
    fn value(&mut self, rt: &mut Runtime, b: &mut CloneBuilder) -> Res<()> {
        let tag = self.count(rt)?;
        let token = match tag {
            0 => CloneToken::Primitive(Value::UNDEFINED),
            1 => CloneToken::Primitive(Value::NULL),
            2 => CloneToken::Primitive(Value::TRUE),
            3 => CloneToken::Primitive(Value::FALSE),
            4 => CloneToken::Primitive(Value::number(self.num(rt)?)),
            5 => CloneToken::Primitive(self.string(rt)?),
            6 => {
                let s = self.string(rt)?;
                CloneToken::Primitive(self.helper(rt, "bigint", &[s])?)
            }
            7 => CloneToken::Ref(u32::try_from(self.count(rt)?).map_err(|_| self.bad(rt))?),
            8 => CloneToken::Boxed(self.boolean(rt)?),
            9 => CloneToken::Boxed(Value::number(self.num(rt)?)),
            10 => CloneToken::Boxed(self.string(rt)?),
            11 => {
                let s = self.string(rt)?;
                CloneToken::Boxed(self.helper(rt, "bigint", &[s])?)
            }
            12 => CloneToken::Date(self.num(rt)?),
            13 => {
                let source = self.string(rt)?;
                CloneToken::RegExp { source, flags: self.string(rt)? }
            }
            14 | 25 => CloneToken::Made(self.bytes(rt)?),
            29 | 30 => {
                let object = self.bytes(rt)?;
                CloneToken::Buffer { object, max: Some(self.count(rt)?) }
            }
            22 | 26 | 27 | 28 | 31 => CloneToken::Made(self.host(rt)?),
            32 => {
                let name = self.string(rt)?;
                let message = self.string(rt)?;
                CloneToken::Made(self.helper(rt, "exception", &[name, message])?)
            }
            34 => {
                let mut args = [self.string(rt)?, Value::NULL, Value::NULL];
                for a in &mut args[1..] {
                    *a = match self.next(rt)? {
                        Item::Null => Value::NULL,
                        Item::Num(n) => Value::number(n),
                        _ => return Err(self.bad(rt)),
                    };
                }
                CloneToken::Made(self.helper(rt, "quota", &args)?)
            }
            33 => {
                // Un flujo que llega carga el area de este realm si aun no lo estaba.
                let kind = self.num(rt)?;
                let mut args = [self.cx.misc(rt, "loadStreams"), Value::number(kind), Value::UNDEFINED, Value::UNDEFINED];
                let ports = if kind == 3.0 { 2 } else { 1 };
                for a in args.iter_mut().skip(2).take(ports) {
                    if self.count(rt)? != 31 {
                        return Err(self.bad(rt));
                    }
                    *a = self.host(rt)?;
                }
                CloneToken::Made(self.helper(rt, "stream", &args)?)
            }
            15 | 16 => {
                let name = if tag == 16 {
                    "DataView"
                } else {
                    let s = self.units(rt)?;
                    let Some(name) = VIEWS.iter().find(|n| n.encode_utf16().eq(s.iter().copied())) else { return Err(self.bad(rt)) };
                    name
                };
                self.open.push(Need::ViewBuffer);
                CloneToken::View(name)
            }
            17 => {
                let n = self.count(rt)?;
                self.open.push(Need::Values(n.saturating_mul(2)));
                CloneToken::Map(n)
            }
            18 => {
                let n = self.count(rt)?;
                self.open.push(Need::Values(n));
                CloneToken::Set(n)
            }
            19 | 35 => {
                let s = self.units(rt)?;
                let name = ERRORS.iter().find(|n| n.encode_utf16().eq(s.iter().copied())).copied().unwrap_or("Error");
                let message = self.optional_string(rt)?;
                let stack = self.optional_string(rt)?;
                self.open.push(if tag == 35 { Need::Cause } else { Need::Close });
                CloneToken::Error { name, message, stack, cause: tag == 35 }
            }
            20 => {
                let len = u32::try_from(self.count(rt)?).map_err(|_| self.bad(rt))?;
                let keys = self.count(rt)?;
                self.open.push(Need::Pairs(keys));
                CloneToken::Array(len)
            }
            21 => {
                let keys = self.count(rt)?;
                self.open.push(Need::Pairs(keys));
                CloneToken::Object
            }
            _ => return Err(self.bad(rt)),
        };
        b.emit(rt, token)
    }
}

const VIEWS: [&str; 12] = [
    "Int8Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "Int16Array",
    "Uint16Array",
    "Int32Array",
    "Uint32Array",
    "Float32Array",
    "Float64Array",
    "BigInt64Array",
    "BigUint64Array",
    "Float16Array",
];
const ERRORS: [&str; 7] = ["Error", "EvalError", "RangeError", "ReferenceError", "SyntaxError", "TypeError", "URIError"];

/// El valor de un mensaje, con los objetos del navegador de sus `Item::Host` ya hechos (`made`, por
/// posicion).
pub(crate) fn read(cx: &Cx, rt: &mut Runtime, items: Vec<Item>, made: Vec<(usize, Rooted)>) -> Res<Value> {
    let mut r = Reader { cx, items: items.into_iter(), at: 0, made, used: 0, open: Vec::new() };
    rt.structured_build(|rt, b| r.run(rt, b))
}

/// Copia dentro del mismo realm: las piezas del recorrido van derechas al montaje.
struct Copy<'a> {
    cx: &'a Cx,
    no: Refusal,
    /// Para guardar (`history.pushState`, notificaciones): sin memoria compartida ni WebAssembly.
    storage: bool,
    builder: &'a mut CloneBuilder,
}

impl CloneSink for Copy<'_> {
    fn emit(&mut self, rt: &mut Runtime, token: CloneToken) -> Result<(), Value> {
        self.builder.emit(rt, token)
    }
    fn data_clone_error(&mut self, rt: &mut Runtime, message: &str) -> Value {
        self.no.error(self.cx, rt, message)
    }
    fn platform(&mut self, rt: &mut Runtime, v: Value) -> Result<(), Value> {
        let cx = self.cx;
        if matches!(rt.type_of(v), ValueType::Symbol | ValueType::Function) {
            return Err(self.no.value(cx, rt, v));
        }
        let record = crate::exc::clone_record(&cx.self_rc(), rt, v)?;
        if !record.is_undefined() {
            let f = cx.misc(rt, "cloneRecord");
            let copy = call(cx, rt, f, Value::UNDEFINED, &[record])?;
            return self.builder.emit(rt, CloneToken::Made(copy));
        }
        if rt.builtin_class(v) != Some("Proxy")
            && let Some(copy) = host_copy(cx, rt, v, self.storage)?
        {
            return self.builder.emit(rt, CloneToken::Made(copy));
        }
        Err(self.no.value(cx, rt, v))
    }
}

/// La copia de un objeto serializable del navegador (los mismos que en un mensaje) y, salvo para
/// guardar, de un `SharedArrayBuffer` o un objeto de WebAssembly; `None` si `v` no es ninguno.
fn host_copy(cx: &Cx, rt: &mut Runtime, v: Value, storage: bool) -> Res<Option<Value>> {
    // Los datos de WebCodecs no se guardan (tampoco en Chrome).
    if storage && (crate::areas::areas().codec_kind)(cx, rt, v) != 0 {
        return Err(dom_err(cx, rt, "DataCloneError", "WebCodecs data cannot be stored."));
    }
    if let Some(copy) = crate::worker::copy_host(cx, rt, v)? {
        return Ok(Some(copy));
    }
    if let Some(m) = rt.shared_memory_of(v) {
        if storage {
            return Err(dom_err(cx, rt, "DataCloneError", "#<SharedArrayBuffer> could not be cloned."));
        }
        if !cx.page.borrow().cross_origin_isolated {
            return Err(crate::worker::not_isolated(cx, rt));
        }
        return crate::worker::shared_buffer_import(cx, rt, m).map(Some);
    }
    match crate::worker::wasm_export(cx, rt, v)? {
        Some(_) if storage => Err(dom_err(cx, rt, "DataCloneError", "A WebAssembly object could not be cloned.")),
        Some(w) => crate::worker::wasm_import(cx, rt, w).map(Some),
        None => Ok(None),
    }
}

/// `StructuredSerialize` y `StructuredDeserialize` seguidos, en el realm activo, que es el de `cx`.
/// `prefix` es lo que antepone el miembro que clona.
pub(crate) fn copy(cx: &Cx, rt: &mut Runtime, v: Value, storage: bool, prefix: String) -> Res<Value> {
    rt.structured_build(|rt, builder| rt.structured_walk(v, &mut Copy { cx, no: Refusal { prefix }, storage, builder }))
}
