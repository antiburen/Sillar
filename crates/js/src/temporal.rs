//! `Temporal`: el puente entre el motor y `sillar-temporal`, que tiene la logica. Nada se crea
//! hasta que un realm lo usa: el espacio de nombres y los prototipos nacen con la primera lectura
//! de `Temporal`, o con el primer `toTemporalInstant`.

pub(crate) mod format;

use crate::builtins::Args;
use crate::heap::*;
use crate::runtime::*;
use crate::value::*;
use sillar_temporal::{CLASSES, Error, Host, MemberKind, NamedZone, R, Slot, Type, Val};

/// El prototipo de cada clase, en el orden de `sillar_temporal::CLASSES`.
const PROTOS: [P; 8] = [
    P::TemporalDuration,
    P::TemporalInstant,
    P::TemporalPlainDate,
    P::TemporalPlainTime,
    P::TemporalPlainDateTime,
    P::TemporalPlainYearMonth,
    P::TemporalPlainMonthDay,
    P::TemporalZonedDateTime,
];

/// `Now`, que no tiene prototipo.
const NOW: usize = 8;

/// El orden de las propiedades del espacio de nombres, el de Chrome.
const ORDER: [usize; 9] = [NOW, 2, 3, 4, 7, 0, 1, 5, 6];

/// Lo que dice a la funcion nativa que miembro es.
fn magic(class: usize, kind: MemberKind, index: usize) -> i32 {
    ((class << 16) | ((kind as usize) << 8) | index) as i32
}

fn member(rt: &mut Runtime, name: &str, len: u32, class: usize, kind: MemberKind, index: usize) -> ObjId {
    rt.native_data(name, len, dispatch, magic(class, kind, index), Value::UNDEFINED)
}

/// El espacio de nombres del realm activo, creado la primera vez.
fn install(rt: &mut Runtime) -> ObjId {
    if rt.proto(P::Temporal) != rt.proto(P::Object) {
        return rt.proto(P::Temporal);
    }
    let ns = rt.new_object();
    rt.protos[P::Temporal as usize] = ns;
    for p in PROTOS {
        rt.protos[p as usize] = rt.new_object();
    }
    for class in ORDER {
        let def = &CLASSES[class];
        let object = if let Some((name, len, _)) = def.constructor {
            let proto = rt.proto(PROTOS[class]);
            let ctor = member(rt, name, len, class, MemberKind::Constructor, 0);
            rt.heap.obj_mut(ctor).flags |= oflags::CTOR;
            rt.heap.add_prop(ctor, atom::PROTOTYPE, 0, Value::obj(proto));
            rt.def(proto, atom::CONSTRUCTOR, Value::obj(ctor), A_WC);
            for (i, (name, len, _)) in def.statics.iter().enumerate() {
                let f = member(rt, name, *len, class, MemberKind::Static, i);
                let key = rt.key(name);
                rt.def(ctor, key, Value::obj(f), A_WC);
            }
            for (i, (name, _)) in def.getters.iter().enumerate() {
                let f = member(rt, &format!("get {name}"), 0, class, MemberKind::Getter, i);
                let key = rt.key(name);
                let _ = rt.define(proto, key, crate::object::Desc::accessor(Value::obj(f), Value::UNDEFINED, A_C));
            }
            for (i, (name, len, _)) in def.methods.iter().enumerate() {
                let f = member(rt, name, *len, class, MemberKind::Method, i);
                let key = rt.key(name);
                rt.def(proto, key, Value::obj(f), A_WC);
            }
            rt.tag(proto, def.tag);
            ctor
        } else {
            let now = rt.new_object();
            for (i, (name, len, _)) in def.statics.iter().enumerate() {
                let f = member(rt, name, *len, class, MemberKind::Static, i);
                let key = rt.key(name);
                rt.def(now, key, Value::obj(f), A_WC);
            }
            rt.tag(now, def.tag);
            now
        };
        let key = rt.key(def.name);
        rt.def(ns, key, Value::obj(object), A_WC);
    }
    rt.tag(ns, "Temporal");
    ns
}

fn namespace(rt: &mut Runtime, _: Args) -> Res<Value> {
    Ok(Value::obj(install(rt)))
}

/// Deja `Temporal` en el global, sin crear nada mas.
pub(crate) fn init(rt: &mut Runtime) {
    let init = rt.native_fn("", 0, namespace);
    let key = rt.key("Temporal");
    let global = Value::obj(rt.global);
    let _ = rt.add_lazy_data(global, key, A_WC, Value::obj(init));
}

/// Los datos internos de un objeto de `Temporal`.
pub(crate) fn slot_of(rt: &Runtime, v: Value) -> Option<&Slot> {
    match v.as_obj().map(|o| &rt.heap.obj(o).kind) {
        Some(Kind::Temporal(s)) => Some(s),
        _ => None,
    }
}

fn new_object(rt: &mut Runtime, proto: Value, slot: Slot) -> Res<Value> {
    rt.charge(size_of::<Slot>())?;
    Ok(Value::obj(rt.new_obj_proto(proto, Kind::Temporal(Box::new(slot)))))
}

/// `Date.prototype.toTemporalInstant`.
pub(crate) fn to_temporal_instant(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (_, t) = rt.this_time(a.this)?;
    if t.is_nan() {
        return Err(rt.range_err("Invalid time value"));
    }
    install(rt);
    let proto = Value::obj(rt.proto(P::TemporalInstant));
    new_object(rt, proto, Slot::Instant(t as i128 * 1_000_000))
}

/// La zona del usuario, con la tabla de `Date`. Se guarda para que todas las fechas de la zona
/// compartan la tabla.
pub(crate) fn system_zone(rt: &mut Runtime) -> NamedZone {
    if let Some(z) = &rt.temporal_zone {
        return z.clone();
    }
    let changes: std::rc::Rc<[(i64, i32)]> =
        if rt.tz_table.is_empty() { [(0, rt.tz_offset_min.saturating_mul(60))].into() } else { rt.tz_table.as_slice().into() };
    let id: std::rc::Rc<str> = rt.local_zone_name().into();
    let zone = NamedZone { canonical: id.clone(), id, changes };
    rt.temporal_zone = Some(zone.clone());
    zone
}

struct Bridge<'a> {
    rt: &'a mut Runtime,
    /// Los valores de la llamada: un [`Val`] es su posicion.
    values: Vec<Value>,
}

impl Bridge<'_> {
    fn push(&mut self, v: Value) -> Val {
        self.rt.keep(v);
        self.values.push(v);
        Val((self.values.len() - 1) as u32)
    }

    fn value(&self, v: Val) -> Value {
        self.values.get(v.0 as usize).copied().unwrap_or(Value::UNDEFINED)
    }

    fn lift<T>(&mut self, r: Res<T>) -> R<T> {
        r.map_err(|e| Error::Thrown(self.push(e)))
    }

    /// El prototipo que da `new_target` a una instancia de la clase `class`.
    fn prototype(&mut self, new_target: Value, class: usize) -> Res<Value> {
        let Some(nt) = new_target.as_obj() else { return Ok(Value::obj(self.rt.proto(PROTOS[class]))) };
        let p = self.rt.get_o(nt, atom::PROTOTYPE)?;
        if p.is_object() {
            return Ok(self.rt.keep(p));
        }
        // El intrinseco del realm de `new_target`, que puede no haberlo creado todavia.
        let realm = self.rt.function_realm(nt)?;
        let back = self.rt.switch_realm(realm).ok();
        if back.is_some() {
            install(self.rt);
        }
        let proto = Value::obj(self.rt.proto(PROTOS[class]));
        if let Some(back) = back {
            self.rt.restore_realm(back);
        }
        Ok(proto)
    }
}

impl Host for Bridge<'_> {
    fn type_of(&mut self, v: Val) -> Type {
        match self.value(v).v() {
            V::Undef | V::Empty | V::Cell(_) => Type::Undefined,
            V::Null => Type::Null,
            V::Bool(_) => Type::Boolean,
            V::Num(_) => Type::Number,
            V::Str(_) => Type::String,
            V::Sym(_) => Type::Symbol,
            V::Big(_) => Type::BigInt,
            V::Obj(_) => Type::Object,
        }
    }

    fn undefined(&mut self) -> Val {
        self.push(Value::UNDEFINED)
    }

    fn null(&mut self) -> Val {
        self.push(Value::NULL)
    }

    fn boolean(&mut self, b: bool) -> Val {
        self.push(Value::boolean(b))
    }

    fn number(&mut self, n: f64) -> Val {
        self.push(Value::number(n))
    }

    fn string(&mut self, s: &str) -> Val {
        let v = self.rt.str(s);
        self.push(v)
    }

    fn bigint(&mut self, n: i128) -> R<Val> {
        let m = n.unsigned_abs();
        let limbs = (0..4).map(|i| (m >> (32 * i)) as u32).collect();
        let r = self.rt.new_big(crate::bigint::Big::new(n < 0, limbs));
        let v = self.lift(r)?;
        Ok(self.push(v))
    }

    fn get(&mut self, obj: Val, name: &str) -> R<Val> {
        let target = self.value(obj);
        let Some(o) = target.as_obj() else { return Ok(self.push(Value::UNDEFINED)) };
        let key = self.rt.key(name);
        let r = self.rt.get(o, key, target);
        let v = self.lift(r)?;
        Ok(self.push(v))
    }

    fn truthy(&mut self, v: Val) -> bool {
        self.rt.truthy(self.value(v))
    }

    fn to_number(&mut self, v: Val) -> R<f64> {
        let v = self.value(v);
        let r = self.rt.to_number(v);
        self.lift(r)
    }

    fn to_string(&mut self, v: Val) -> R<String> {
        let v = self.value(v);
        let r = self.rt.to_rust_string(v);
        self.lift(r)
    }

    fn to_primitive_string(&mut self, v: Val) -> R<Val> {
        let v = self.value(v);
        let r = self.rt.to_primitive(v, 2);
        let v = self.lift(r)?;
        Ok(self.push(v))
    }

    fn to_bigint(&mut self, v: Val) -> R<Option<i128>> {
        let v = self.value(v);
        let r = self.rt.to_bigint(v);
        let big = self.lift(r)?;
        if big.mag.len() > 4 {
            return Ok(None);
        }
        let m = big.mag.iter().rev().fold(0u128, |acc, &d| (acc << 32) | u128::from(d));
        Ok(i128::try_from(m).ok().map(|m| if big.neg { -m } else { m }))
    }

    fn slot(&mut self, v: Val) -> Option<Slot> {
        slot_of(self.rt, self.value(v)).cloned()
    }

    fn create(&mut self, slot: Slot, new_target: Option<Val>) -> R<Val> {
        let nt = new_target.map_or(Value::UNDEFINED, |v| self.value(v));
        let proto = self.prototype(nt, slot.class());
        let proto = self.lift(proto)?;
        let r = new_object(self.rt, proto, slot);
        let v = self.lift(r)?;
        Ok(self.push(v))
    }

    fn now_ms(&mut self) -> i64 {
        self.rt.now_ms() as i64
    }

    fn system_zone(&mut self) -> NamedZone {
        system_zone(self.rt)
    }

    fn named_zone(&mut self, id: &str) -> Option<NamedZone> {
        // La del usuario, con su misma tabla.
        let local = system_zone(self.rt);
        if local.id.eq_ignore_ascii_case(id) {
            return Some(local);
        }
        let z = crate::intl::zones::zone_rules(self.rt, id)?;
        Some(NamedZone { id: z.iana.into(), canonical: z.canonical.into(), changes: z.changes })
    }

    fn locale_string(&mut self, this: Val, locales: Val, options: Val) -> R<Val> {
        let (this, locales, options) = (self.value(this), self.value(locales), self.value(options));
        let r = format::temporal_to_locale_string(self.rt, this, locales, options);
        let v = self.lift(r)?;
        Ok(self.push(v))
    }
}

/// La funcion de todos los miembros.
fn dispatch(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (code, _) = rt.fn_data(&a);
    let code = code as usize;
    let (class, index) = (code >> 16, code & 0xFF);
    let kind = [MemberKind::Constructor, MemberKind::Static, MemberKind::Method, MemberKind::Getter][(code >> 8) & 0xFF];
    if matches!(kind, MemberKind::Method | MemberKind::Getter) && slot_of(rt, a.this).is_none_or(|s| s.class() != class) {
        let def = &CLASSES[class];
        let name = if kind == MemberKind::Method { def.methods[index].0 } else { def.getters[index].0 };
        let shown = rt.show(a.this);
        return Err(rt.type_err(&format!("Method {}.prototype.{name} called on incompatible receiver {shown}", def.tag)));
    }
    let args = rt.args_vec(&a);
    let mut bridge = Bridge { rt, values: Vec::with_capacity(8) };
    let this = bridge.push(a.this);
    let args: Vec<Val> = args.into_iter().map(|v| bridge.push(v)).collect();
    let new_target = (!a.new_target.is_empty() && !a.new_target.is_undefined()).then(|| bridge.push(a.new_target));
    match sillar_temporal::call(&mut bridge, class, kind, index, this, &args, new_target) {
        Ok(v) => Ok(bridge.value(v)),
        Err(Error::Thrown(v)) => Err(bridge.value(v)),
        Err(Error::Type(m)) => Err(bridge.rt.type_err(&m)),
        Err(Error::Range(m)) => Err(bridge.rt.range_err(&m)),
    }
}
