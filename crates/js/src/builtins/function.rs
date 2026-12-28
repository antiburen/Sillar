//! Function y sus variantes (generadores, async).

use super::*;
use crate::bytecode::flags;
use crate::fast::{FORWARD_APPLY, FORWARD_CALL};
use crate::interp::ArgSource;

fn noop(_: &mut Runtime, _: Args) -> Res<Value> {
    Ok(Value::UNDEFINED)
}
const RESTRICTED: &str =
    "'caller', 'callee', and 'arguments' properties may not be accessed on strict mode functions or the arguments objects for calls to them";

fn throw_type_error(rt: &mut Runtime, _: Args) -> Res<Value> {
    Err(rt.type_err(RESTRICTED))
}

// `f.caller` y `f.arguments`, como en los navegadores: solo en funciones laxas corrientes, y leen la
// pila en el momento de la lectura, sin que las llamadas guarden nada de mas.
fn sloppy_function(rt: &mut Runtime, a: &Args) -> Res<ObjId> {
    if let Some(o) = a.this.as_obj()
        && let Kind::Func(d) = &rt.heap.obj(o).kind
        && d.code.flags & (flags::STRICT | flags::ARROW | flags::NO_CTOR) == 0
    {
        return Ok(o);
    }
    Err(rt.type_err(RESTRICTED))
}

fn fn_set_restricted(rt: &mut Runtime, a: Args) -> Res<Value> {
    sloppy_function(rt, &a)?;
    Ok(Value::UNDEFINED)
}

/// La funcion que llamo a la activacion mas reciente de `f`. Se saltan los guiones y los `eval`, y
/// `call`, `apply` y `Reflect` no cuentan; null si quien llama es estricto, de la biblioteca o
/// nadie. Los documentos de un runtime son del mismo origen, asi que cruzar de realm no filtra nada.
fn fn_get_caller(rt: &mut Runtime, a: Args) -> Res<Value> {
    let f = sloppy_function(rt, &a)?;
    let Some(mut i) = rt.frames.iter().rposition(|fr| fr.func == f) else { return Ok(Value::NULL) };
    loop {
        // Las nativas que hay entre este marco y el de debajo.
        for k in (0..rt.natives.len()).rev() {
            let n = rt.natives[k];
            if n.depth as usize == i && n.f != u32::MAX && rt.native_line(n).is_some() && rt.data_name(ObjId(n.f)).as_deref() != Some("eval") {
                return Ok(Value::NULL);
            }
        }
        if i == 0 {
            return Ok(Value::NULL);
        }
        i -= 1;
        let caller = rt.frames[i].func;
        let Some(d) = rt.heap.func(caller) else { return Ok(Value::NULL) };
        if d.code.flags & flags::TOPLEVEL != 0 {
            continue;
        }
        let censored = d.code.flags & flags::STRICT != 0 || d.code.consts.source.is_builtin();
        return Ok(if censored { Value::NULL } else { Value::obj(caller) });
    }
}

/// Un objeto `arguments` nuevo, sin mapear, con lo que tiene ahora la activacion mas reciente de `f`.
/// De los argumentos que sobran solo quedan los que la funcion guarda: los de su `arguments`, su
/// resto o el resto sin nombre de las que leen `.arguments`; los demas salen `undefined`.
fn fn_get_arguments(rt: &mut Runtime, a: Args) -> Res<Value> {
    let f = sloppy_function(rt, &a)?;
    let Some(fr) = rt.frames.iter().rev().find(|fr| fr.func == f) else { return Ok(Value::NULL) };
    let (base, argc) = (fr.base as usize, fr.argc as usize);
    let Some(code) = rt.heap.func(f).map(|d| d.code.clone()) else { return Ok(Value::NULL) };
    let read = |rt: &Runtime, r: usize| {
        let v = rt.stack.get(base + r).copied().unwrap_or(Value::UNDEFINED);
        v.as_cell().map_or(v, |c| rt.heap.cell(c))
    };
    let np = code.nparams as usize;
    let (kept, skip) = if code.flags & flags::HAS_ARGS != 0 {
        (read(rt, code.args_reg as usize), 0)
    } else if code.flags & flags::HAS_REST != 0 {
        (read(rt, code.rest_reg as usize), np)
    } else {
        (Value::UNDEFINED, np)
    };
    let kept = kept.as_obj().filter(|&o| matches!(rt.heap.obj(o).kind, Kind::Array(_) | Kind::Arguments(_)));
    let list = (0..argc)
        .map(|k| {
            let v = if k < np { read(rt, k) } else { kept.and_then(|o| rt.heap.obj(o).elems().get(k - skip).copied()).unwrap_or(Value::UNDEFINED) };
            if v.is_empty() { Value::UNDEFINED } else { v }
        })
        .collect();
    Ok(Value::obj(rt.make_arguments(list, f, false)))
}

/// Selector del `Function` de [`Runtime::unguarded_compilers`].
const UNGUARDED: i32 = 4;

impl Runtime {
    /// Ver [`Runtime::unguarded_compilers`].
    pub(crate) fn make_unguarded_compilers(&mut self) -> (Value, Value) {
        let function = self.native_data("Function", 1, function_ctor, UNGUARDED, Value::UNDEFINED);
        let eval = self.native_fn("eval", 1, super::global::unguarded_eval);
        (self.keep(Value::obj(function)), self.keep(Value::obj(eval)))
    }
}

fn function_ctor(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (kind, _) = rt.fn_data(&a);
    let args = rt.args_vec(&a);
    let (params, body) = match args.split_last() {
        Some((b, p)) => (p, *b),
        None => (&[][..], Value::str(sk(atom::EMPTY))),
    };
    let f = rt.make_dynamic_function(params, body, kind as u8 & 3, kind & UNGUARDED == 0)?;
    // Con `new` desde una subclase, el prototipo sale de new.target.
    if !a.new_target.is_empty()
        && a.new_target != Value::obj(a.callee)
        && let Some(fo) = f.as_obj()
    {
        let default = [P::Function, P::GeneratorFn, P::AsyncFn, P::AsyncGeneratorFn][kind as usize & 3];
        let p = rt.proto_from_ctor(a.new_target, default)?;
        rt.heap.obj_mut(fo).proto = (p).into();
    }
    Ok(f)
}

fn fn_apply(rt: &mut Runtime, a: Args) -> Res<Value> {
    if !rt.is_callable(a.this) {
        return Err(rt.type_err("Function.prototype.apply was called on a non-function"));
    }
    let list = rt.arg(&a, 1);
    if list.is_nullish() {
        return rt.call(a.this, rt.arg(&a, 0), &[]);
    }
    // Un array sin huecos se copia de donde esta: leerlo no ejecuta nada.
    if let Some(o) = list.as_obj()
        && rt.is_full(o)
    {
        return rt.call_with(a.this, rt.arg(&a, 0), ArgSource::Elems(o));
    }
    let args = rt.list_from(list)?;
    rt.call(a.this, rt.arg(&a, 0), &args)
}
fn fn_call(rt: &mut Runtime, a: Args) -> Res<Value> {
    if !rt.is_callable(a.this) {
        return Err(rt.type_err("Function.prototype.call was called on a non-function"));
    }
    // El primero es el `this`; los demas se copian de donde estan.
    let n = (a.argc as usize).saturating_sub(1);
    let from = a.base as usize + usize::from(n > 0);
    rt.call_with(a.this, rt.arg(&a, 0), ArgSource::Stack { from, n })
}
fn fn_bind(rt: &mut Runtime, a: Args) -> Res<Value> {
    let Some(target) = a.this.as_obj().filter(|_| rt.is_callable(a.this)) else {
        return Err(rt.type_err("Bind must be called on a function"));
    };
    // Los atados se copian de la pila una sola vez; sin ninguno no se pide memoria.
    let this = rt.arg(&a, 0);
    let bound = rt.stack[a.base as usize + usize::from(a.argc > 0)..(a.base + a.argc) as usize].to_vec();
    let nbound = bound.len();
    let proto = rt.get_proto(target)?;
    let mut fl = oflags::EXTENSIBLE | oflags::CALLABLE;
    if rt.is_ctor(a.this) {
        fl |= oflags::CTOR;
    }
    let f = rt.alloc(Object { proto: proto.into(), kind: Kind::Bound(Box::new((a.this, this, bound))), flags: fl, ..Object::default() });
    let mut len = 0.0;
    if rt.has_own(target, atom::LENGTH)? {
        let l = rt.get_o(target, atom::LENGTH)?;
        if let Some(n) = l.as_number() {
            len = if n.is_infinite() { if n > 0.0 { n } else { 0.0 } } else { (n.trunc() - nbound as f64).max(0.0) };
            if len.is_nan() {
                len = 0.0;
            }
        }
    }
    rt.heap.add_prop(f, atom::LENGTH, A_C, Value::number(len + 0.0));
    let name = rt.get_o(target, atom::NAME)?;
    let bound_s = rt.str("bound ");
    let name = match (bound_s.as_str(), name.as_str()) {
        (Some(b), Some(n)) => rt.concat(b, n)?,
        _ => bound_s,
    };
    rt.heap.add_prop(f, atom::NAME, A_C, name);
    Ok(Value::obj(f))
}

pub(crate) fn fn_to_string(rt: &mut Runtime, a: Args) -> Res<Value> {
    let Some(o) = a.this.as_obj().filter(|_| rt.is_callable(a.this)) else {
        return Err(rt.type_err("Function.prototype.toString requires that 'this' be a Function"));
    };
    function_text(rt, o)
}

/// Lo que da `Function.prototype.toString` de la funcion `o`.
pub(crate) fn function_text(rt: &mut Runtime, o: ObjId) -> Res<Value> {
    if let Kind::Func(d) = &rt.heap.obj(o).kind {
        let (s, e) = d.code.src;
        let source = &d.code.consts.source;
        let text = &source.text;
        if (s as usize) < (e as usize) && (e as usize) <= text.len() && !source.is_builtin() {
            let units = text.units(s as usize, e as usize);
            return Ok(rt.new_string(Str::from_u16(&units)));
        }
    }
    // Como V8: las ligadas y los proxies se escriben sin nombre (`function () { [native code] }`).
    let name = match rt.own(o, atom::NAME) {
        _ if matches!(rt.heap.obj(o).kind, Kind::Bound(..) | Kind::Proxy(..)) => String::new(),
        Own::Data(v, _) if v.is_string() => rt.to_rust_string(v)?,
        _ => String::new(),
    };
    // Un accesor cuyo nombre no es un identificador (`get $&`) se escribe sin el, para que el
    // texto siga siendo `NativeFunction`.
    let name = match name.split_once(' ') {
        Some((p @ ("get" | "set"), b))
            if !b.starts_with('[') && (b.starts_with(|c: char| c.is_ascii_digit()) || !b.chars().all(|c| c == '$' || c == '_' || c.is_alphanumeric())) =>
        {
            p.to_string()
        }
        _ => name,
    };
    Ok(rt.str(&format!("function {name}() {{ [native code] }}")))
}
fn fn_has_instance(rt: &mut Runtime, a: Args) -> Res<Value> {
    let Some(c) = a.this.as_obj() else { return Ok(Value::FALSE) };
    let v = rt.arg(&a, 0);
    Ok(Value::boolean(rt.ordinary_has_instance(c, v)?))
}

pub(super) fn init(rt: &mut Runtime) {
    let fp = rt.proto(P::Function);
    {
        let o = rt.heap.obj_mut(fp);
        o.kind = Kind::Native(noop, 0);
        o.flags |= oflags::CALLABLE;
    }
    rt.heap.add_prop(fp, atom::LENGTH, A_C, Value::int(0));
    rt.heap.add_prop(fp, atom::NAME, A_C, Value::str(sk(atom::EMPTY)));
    let ctor = rt.make_ctor("Function", 1, function_ctor, fp);
    let apply = rt.method(fp, "apply", 2, fn_apply);
    rt.method(fp, "bind", 1, fn_bind);
    let call = rt.method(fp, "call", 1, fn_call);
    rt.heap.obj_mut(apply).kind = Kind::Native(fn_apply, FORWARD_APPLY);
    rt.heap.obj_mut(call).kind = Kind::Native(fn_call, FORWARD_CALL);
    rt.method(fp, "toString", 0, fn_to_string);

    // %ThrowTypeError%: unico, congelado.
    let tte = rt.native_fn("", 0, throw_type_error);
    let _ = rt.define(tte, atom::LENGTH, Desc::data(Value::int(0), 0));
    let _ = rt.define(tte, atom::NAME, Desc::data(Value::str(sk(atom::EMPTY)), 0));
    rt.heap.obj_mut(tte).flags &= !oflags::EXTENSIBLE;
    rt.protos[P::ThrowTypeError as usize] = tte;
    for (k, get_name, set_name, get) in [
        (atom::ARGUMENTS, "get arguments", "set arguments", fn_get_arguments as NativeFn),
        (atom::CALLER, "get caller", "set caller", fn_get_caller as NativeFn),
    ] {
        let get = rt.native_fn(get_name, 0, get);
        let set = rt.native_fn(set_name, 1, fn_set_restricted);
        let _ = rt.define(fp, k, Desc::accessor(Value::obj(get), Value::obj(set), A_C));
    }

    let hi = rt.native_fn("[Symbol.hasInstance]", 1, fn_has_instance);
    rt.def(fp, sym::HAS_INSTANCE, Value::obj(hi), 0);

    // Constructores de funciones generadoras y async: no son globales.
    for (kind, p, name, inst) in [
        (1, P::GeneratorFn, "GeneratorFunction", Some(P::Generator)),
        (2, P::AsyncFn, "AsyncFunction", None),
        (3, P::AsyncGeneratorFn, "AsyncGeneratorFunction", Some(P::AsyncGenerator)),
    ] {
        let proto = rt.proto(p);
        rt.heap.obj_mut(proto).proto = (Value::obj(fp)).into();
        let c = rt.native_data(name, 1, function_ctor, kind, Value::UNDEFINED);
        rt.heap.obj_mut(c).flags |= oflags::CTOR;
        rt.heap.obj_mut(c).proto = (Value::obj(ctor)).into();
        rt.heap.add_prop(c, atom::PROTOTYPE, 0, Value::obj(proto));
        rt.def(proto, atom::CONSTRUCTOR, Value::obj(c), A_C);
        rt.tag(proto, name);
        if let Some(i) = inst {
            let ip = rt.proto(i);
            rt.def(proto, atom::PROTOTYPE, Value::obj(ip), A_C);
            rt.def(ip, atom::CONSTRUCTOR, Value::obj(proto), A_C);
        }
    }
}
