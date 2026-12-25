//! Error y sus subtipos.

use super::*;

const KINDS: [(P, &str); 7] = [
    (P::Error, "Error"),
    (P::EvalError, "EvalError"),
    (P::RangeError, "RangeError"),
    (P::ReferenceError, "ReferenceError"),
    (P::SyntaxError, "SyntaxError"),
    (P::TypeError, "TypeError"),
    (P::UriError, "URIError"),
];

fn install_cause(rt: &mut Runtime, o: ObjId, options: Value) -> Res<()> {
    if let Some(opts) = options.as_obj()
        && rt.has(opts, atom::CAUSE)?
    {
        let c = rt.get_o(opts, atom::CAUSE)?;
        rt.def(o, atom::CAUSE, c, A_WC);
    }
    Ok(())
}

fn is_error(rt: &mut Runtime, a: Args) -> Res<Value> {
    let v = rt.arg(&a, 0);
    let yes = v.as_obj().is_some_and(|o| match rt.heap.obj(o).kind {
        Kind::Error => true,
        Kind::Host(class, ..) => rt.class_ref(class).is_some_and(|c| c.error_data),
        _ => false,
    });
    Ok(Value::boolean(yes))
}

fn error_ctor(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (kind, _) = rt.fn_data(&a);
    let nt = if a.new_target.is_empty() { Value::obj(a.callee) } else { a.new_target };
    let proto = rt.proto_from_ctor(nt, KINDS[kind as usize].0)?;
    let o = rt.new_obj_proto(proto, Kind::Error);
    rt.add_stack(o);
    let msg = rt.arg(&a, 0);
    if !msg.is_undefined() {
        let m = rt.to_string(msg)?;
        rt.def(o, atom::MESSAGE, m, A_WC);
    }
    install_cause(rt, o, rt.arg(&a, 1))?;
    // Como en V8, el propio constructor no sale en la pila.
    rt.hide_native();
    rt.capture_stack(o);
    Ok(Value::obj(o))
}

fn aggregate_ctor(rt: &mut Runtime, a: Args) -> Res<Value> {
    let nt = if a.new_target.is_empty() { Value::obj(a.callee) } else { a.new_target };
    let proto = rt.proto_from_ctor(nt, P::AggregateError)?;
    let o = rt.new_obj_proto(proto, Kind::Error);
    rt.add_stack(o);
    let msg = rt.arg(&a, 1);
    if !msg.is_undefined() {
        let m = rt.to_string(msg)?;
        rt.def(o, atom::MESSAGE, m, A_WC);
    }
    install_cause(rt, o, rt.arg(&a, 2))?;
    let list = rt.iterate(rt.arg(&a, 0))?;
    let arr = rt.new_array(list);
    rt.def(o, atom::ERRORS, Value::obj(arr), A_WC);
    // Como en V8, el propio constructor no sale en la pila.
    rt.hide_native();
    rt.capture_stack(o);
    Ok(Value::obj(o))
}

/// `Error.captureStackTrace(objeto, funcion?)` de V8: pone en `objeto.stack` la traza actual,
/// sin las lineas desde la llamada mas reciente a `funcion` hacia arriba si se da.
fn capture_stack_trace(rt: &mut Runtime, a: Args) -> Res<Value> {
    let Some(o) = rt.arg(&a, 0).as_obj() else { return Err(rt.type_err("invalid_argument")) };
    let f = rt.arg(&a, 1).as_obj();
    // Con `fn`, se quitan las lineas hasta la suya incluida; si no esta en la pila, todas (V8).
    let skip = match f {
        Some(f) => rt.frames.iter().rev().position(|fr| fr.func == f).map_or(usize::MAX, |i| i + 1),
        None => 0,
    };
    rt.hide_native();
    let s = rt.stack_text(o, skip);
    let get = Value::obj(rt.proto(P::StackGet));
    let set = Value::obj(rt.proto(P::StackSet));
    if !rt.define(o, atom::STACK, Desc::accessor(get, set, A_C))? {
        return Err(rt.type_err("Cannot define property stack, object is not extensible"));
    }
    if rt.stack_value(o).is_none() {
        rt.add_stack_slot(o);
    }
    rt.set_stack(o, s);
    attach_sites(rt, o, skip);
    Ok(Value::UNDEFINED)
}

/// El getter de `stack`: el texto guardado de `this`, sin buscarlo en su cadena de prototipos.
/// Como V8, se formatea en la primera lectura: con el `Error.prepareStackTrace` que haya
/// entonces, y ya no cambia (`undefined` en la ranura de los sitios).
fn stack_get(rt: &mut Runtime, a: Args) -> Res<Value> {
    let Some(o) = a.this.as_obj() else { return Ok(Value::UNDEFINED) };
    if !rt.preparing
        && let Some(sym) = rt.frames_sym.map(PropKey::Sym)
        && let Some(text) = rt.stack_value(o).and_then(Value::as_str)
        && let saved = rt.own_data(o, sym)
        && saved != Some(Value::UNDEFINED)
    {
        if let Some(hook) = prepare_hook(rt) {
            let sites = match saved.filter(|v| v.as_obj().is_some()) {
                Some(sites) => sites,
                None => {
                    let text = rt.s(text).to_string();
                    let fields = rt.sites_from_text(&text);
                    call_sites(rt, fields)
                }
            };
            let ctor = Value::obj(rt.proto(P::ErrorCtor));
            rt.preparing = true;
            let out = rt.call(hook, ctor, &[a.this, sites]);
            rt.preparing = false;
            rt.set_stack(o, out?);
        }
        rt.def(o, sym, Value::UNDEFINED, A_WC);
    }
    Ok(rt.stack_value(o).unwrap_or(Value::UNDEFINED))
}

/// `Error.prepareStackTrace` del realm, si es una funcion (leida sin ejecutar codigo).
fn prepare_hook(rt: &mut Runtime) -> Option<Value> {
    let error = rt.proto(P::ErrorCtor);
    let k = rt.key("prepareStackTrace");
    let f = rt.own_data(error, k)?;
    let o = f.as_obj()?;
    (rt.heap.obj(o).flags & oflags::CALLABLE != 0).then_some(f)
}

/// Al capturar la pila de `o` con `prepareStackTrace` puesto, guarda sus `CallSite` para
/// llamarlo al leer `stack`; sin el, no cuesta mas que mirarlo.
pub(crate) fn attach_sites(rt: &mut Runtime, o: ObjId, skip: usize) {
    let Some(sym) = rt.frames_sym.map(PropKey::Sym) else { return };
    if rt.preparing || prepare_hook(rt).is_none() {
        // Recien capturada: aun sin leer.
        if rt.own_data(o, sym).is_some() {
            rt.def(o, sym, Value::NULL, A_WC);
        }
        return;
    }
    let fields = rt.stack_sites(skip);
    let list = call_sites(rt, fields);
    rt.def(o, sym, list, A_WC);
}

/// El array de `CallSite` con esos datos.
fn call_sites(rt: &mut Runtime, sites: Vec<Value>) -> Value {
    let proto = call_site_proto(rt);
    let list = sites
        .into_iter()
        .map(|fields| {
            let site = rt.new_obj_proto(Value::obj(proto), Kind::Plain);
            if let Some(s) = rt.site_sym {
                rt.heap.add_prop(site, PropKey::Sym(s), 0, fields);
            }
            Value::obj(site)
        })
        .collect();
    Value::obj(rt.new_array(list))
}

/// Los metodos de un `CallSite`, en el orden de V8, que es tambien el de sus datos.
const SITE_METHODS: [&str; 22] = [
    "getColumnNumber",
    "getEnclosingColumnNumber",
    "getEnclosingLineNumber",
    "getEvalOrigin",
    "getFileName",
    "getFunction",
    "getFunctionName",
    "getLineNumber",
    "getMethodName",
    "getPosition",
    "getPromiseIndex",
    "getScriptNameOrSourceURL",
    "getScriptHash",
    "getThis",
    "getTypeName",
    "isAsync",
    "isConstructor",
    "isEval",
    "isNative",
    "isPromiseAll",
    "isToplevel",
    "toString",
];

/// Huecos del dato del getter de `stack`, tras los tres simbolos.
const SITE_PROTO: usize = 3;
const PAIR: usize = 4;

/// El dato del getter de `stack` del realm.
fn stack_data(rt: &mut Runtime) -> Option<ObjId> {
    let get = rt.proto(P::StackGet);
    match &rt.heap.obj(get).kind {
        Kind::NativeData(_, d) => d.1.as_obj(),
        _ => None,
    }
}

/// El accesor (getter y setter) que llevan como `stack` los errores del realm.
pub(crate) fn stack_pair(rt: &mut Runtime) -> Option<Value> {
    let data = stack_data(rt)?;
    rt.heap.obj(data).elems().get(PAIR).copied().filter(|v| !v.is_undefined())
}

/// El prototipo de `CallSite` del realm, que se crea la primera vez que hace falta y se guarda
/// con el getter de `stack`.
fn call_site_proto(rt: &mut Runtime) -> ObjId {
    let data = stack_data(rt);
    if let Some(p) = data.and_then(|d| rt.heap.obj(d).elems().get(SITE_PROTO)?.as_obj()) {
        return p;
    }
    let proto = rt.new_obj(P::Object, Kind::Plain);
    if let Some(d) = data {
        rt.def(d, PropKey::Index(SITE_PROTO as u32), Value::obj(proto), A_WEC);
    }
    let ctor = rt.native_data("CallSite", 0, call_site_ctor, 0, Value::UNDEFINED);
    rt.heap.obj_mut(ctor).flags |= oflags::CTOR;
    rt.heap.add_prop(ctor, atom::PROTOTYPE, 0, Value::obj(proto));
    rt.def(proto, atom::CONSTRUCTOR, Value::obj(ctor), A_WC);
    for (i, name) in SITE_METHODS.iter().enumerate() {
        let f = rt.native_data(name, 0, site_field, i as i32, Value::UNDEFINED);
        let k = rt.key(name);
        rt.def(proto, k, Value::obj(f), 0);
    }
    proto
}

fn call_site_ctor(rt: &mut Runtime, _: Args) -> Res<Value> {
    Err(rt.type_err("Not supported"))
}

fn site_field(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (i, _) = rt.fn_data(&a);
    let fields = match (a.this.as_obj(), rt.site_sym) {
        (Some(o), Some(s)) => rt.own_data(o, PropKey::Sym(s)).and_then(|v| v.as_obj()),
        _ => None,
    };
    match fields.and_then(|f| rt.heap.obj(f).elems().get(i as usize).copied()) {
        Some(v) => Ok(v),
        None => {
            let name = SITE_METHODS.get(i as usize).copied().unwrap_or_default();
            Err(rt.type_err(&format!("CallSite method {name} expects CallSite as receiver")))
        }
    }
}

fn stack_set(rt: &mut Runtime, a: Args) -> Res<Value> {
    if let Some(o) = a.this.as_obj()
        && rt.stack_value(o).is_some()
    {
        let v = rt.arg(&a, 0);
        rt.set_stack(o, v);
        if let Some(sym) = rt.frames_sym.map(PropKey::Sym) {
            rt.def(o, sym, Value::UNDEFINED, A_WC);
        }
    }
    Ok(Value::UNDEFINED)
}

fn error_to_string(rt: &mut Runtime, a: Args) -> Res<Value> {
    let o = rt.this_obj(&a, "Error.prototype.toString")?;
    let name = rt.get_o(o, atom::NAME)?;
    let name = if name.is_undefined() { "Error".to_string() } else { rt.to_rust_string(name)? };
    let msg = rt.get_o(o, atom::MESSAGE)?;
    let msg = if msg.is_undefined() { String::new() } else { rt.to_rust_string(msg)? };
    Ok(rt.str(&match (name.is_empty(), msg.is_empty()) {
        (true, _) => msg,
        (_, true) => name,
        _ => format!("{name}: {msg}"),
    }))
}

pub(super) fn init(rt: &mut Runtime) {
    let mut syms = [rt.stack_sym, rt.frames_sym, rt.site_sym];
    for s in &mut syms {
        if s.is_none()
            && let V::Sym(new) = rt.new_symbol(None, true).v()
        {
            *s = Some(new);
        }
    }
    [rt.stack_sym, rt.frames_sym, rt.site_sym] = syms;
    // El getter lleva como dato los simbolos (con el viven mientras viva un realm), un hueco para
    // el prototipo de `CallSite` y el par de accesores que llevan los errores.
    let mut data: Vec<Value> = syms.iter().flatten().map(|&s| Value::sym(s)).collect();
    data.extend([Value::UNDEFINED, Value::UNDEFINED]);
    let data = rt.new_array(data);
    let get = rt.native_data("", 0, stack_get, 0, Value::obj(data));
    let set = rt.native_data("", 1, stack_set, 0, Value::UNDEFINED);
    rt.protos[P::StackGet as usize] = get;
    rt.protos[P::StackSet as usize] = set;
    let pair = Value::cell(rt.heap.alloc_cell(Value::obj(get), Value::obj(set)));
    rt.heap.obj_mut(data).elems_mut()[PAIR] = pair;
    let base = rt.proto(P::Error);
    let mut base_ctor = None;
    for (i, (p, name)) in KINDS.into_iter().enumerate() {
        let proto = rt.proto(p);
        let c = rt.native_data(name, 1, error_ctor, i as i32, Value::UNDEFINED);
        rt.heap.obj_mut(c).flags |= oflags::CTOR;
        rt.heap.add_prop(c, atom::PROTOTYPE, 0, Value::obj(proto));
        rt.def(proto, atom::CONSTRUCTOR, Value::obj(c), A_WC);
        let k = rt.key(name);
        let g = rt.global;
        rt.def(g, k, Value::obj(c), A_WC);
        let n = rt.str(name);
        rt.def(proto, atom::NAME, n, A_WC);
        rt.def(proto, atom::MESSAGE, Value::str(sk(atom::EMPTY)), A_WC);
        match base_ctor {
            None => {
                base_ctor = Some(c);
                rt.protos[P::ErrorCtor as usize] = c;
                // V8: cuantas lineas lleva `stack`.
                let k = rt.key("stackTraceLimit");
                rt.def(c, k, Value::int(10), A_WEC);
                rt.method(c, "captureStackTrace", 2, capture_stack_trace);
                rt.method(c, "isError", 1, is_error);
            }
            Some(b) => {
                rt.heap.obj_mut(proto).proto = (Value::obj(base)).into();
                rt.heap.obj_mut(c).proto = (Value::obj(b)).into();
            }
        }
    }
    rt.method(base, "toString", 0, error_to_string);
    let ap = rt.proto(P::AggregateError);
    rt.heap.obj_mut(ap).proto = (Value::obj(base)).into();
    let c = rt.make_ctor("AggregateError", 2, aggregate_ctor, ap);
    if let Some(b) = base_ctor {
        rt.heap.obj_mut(c).proto = (Value::obj(b)).into();
    }
    let n = rt.str("AggregateError");
    rt.def(ap, atom::NAME, n, A_WC);
    rt.def(ap, atom::MESSAGE, Value::str(sk(atom::EMPTY)), A_WC);
}
