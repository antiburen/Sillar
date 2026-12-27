//! `Intl.RelativeTimeFormat`, `Intl.ListFormat` e `Intl.DisplayNames`, sobre `sillar_intl`.

use super::number;
use super::*;
pub(crate) use sillar_intl::list::ListFormat;
pub(crate) use sillar_intl::names::DisplayNames;
use sillar_intl::relative::REL_UNITS;
pub(crate) use sillar_intl::relative::Relative;

// ---- RelativeTimeFormat ----

fn this_rel(rt: &mut Runtime, v: Value) -> Res<Rc<Relative>> {
    match rt.intl_state(v) {
        Some(State::Relative(r)) => Ok(r.clone()),
        _ => Err(rt.type_err("Intl.RelativeTimeFormat method called on incompatible receiver")),
    }
}

fn rel_ctor(rt: &mut Runtime, a: Args) -> Res<Value> {
    if a.new_target.is_empty() {
        return Err(rt.type_err("Constructor Intl.RelativeTimeFormat requires 'new'"));
    }
    let proto = rt.proto_from_ctor(a.new_target, P::IntlRelativeTimeFormat)?;
    let requested = rt.canonical_locales(rt.arg(&a, 0))?;
    let o = rt.coerce_opts(rt.arg(&a, 1))?;
    rt.opt_matcher(o)?;
    let nu = rt.opt_string(o, "numberingSystem")?;
    if let Some(n) = &nu
        && !locale::is_type(n)
    {
        return Err(rt.range_err("Invalid numberingSystem"));
    }
    let mut keys = [KeyReq::new("nu", &["latn"], nu)];
    let r = rt.resolve_locale(&requested, &mut keys);
    let style = rt.opt_enum_or(o, "style", &["long", "short", "narrow"], "long")?;
    let numeric = rt.opt_enum_or(o, "numeric", &["always", "auto"], "always")?;
    Ok(Value::obj(rt.intl_object(proto, State::Relative(Rc::new(Relative { nf: number::plain(&r), style, numeric })))))
}

/// format (0) y formatToParts (1).
fn rel_format(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (which, _) = rt.fn_data(&a);
    let r = this_rel(rt, a.this)?;
    let value = rt.to_number(rt.arg(&a, 0))?;
    let unit = rt.to_rust_string(rt.arg(&a, 1))?;
    let singular = unit.strip_suffix('s').unwrap_or(&unit);
    let Some(unit) = REL_UNITS.iter().find(|u| **u == singular).copied() else {
        return Err(rt.range_err(&format!("Invalid unit argument for format() '{}'", unit.chars().take(32).collect::<String>())));
    };
    if !value.is_finite() {
        return Err(rt.range_err("Invalid time value"));
    }
    let (parts, units) = r.parts(value, unit);
    if which == 0 { Ok(rt.str(&join(&parts))) } else { rt.parts_array(&parts, Some(("unit", &units))) }
}

fn rel_resolved(rt: &mut Runtime, a: Args) -> Res<Value> {
    let r = this_rel(rt, a.this)?;
    let props = [("locale", rt.str(&r.nf.locale)), ("style", rt.str(r.style)), ("numeric", rt.str(r.numeric)), ("numberingSystem", rt.str("latn"))];
    rt.plain(&props)
}

// ---- ListFormat ----

fn this_list(rt: &mut Runtime, v: Value) -> Res<Rc<ListFormat>> {
    match rt.intl_state(v) {
        Some(State::List(l)) => Ok(l.clone()),
        _ => Err(rt.type_err("Intl.ListFormat method called on incompatible receiver")),
    }
}

fn list_ctor(rt: &mut Runtime, a: Args) -> Res<Value> {
    if a.new_target.is_empty() {
        return Err(rt.type_err("Constructor Intl.ListFormat requires 'new'"));
    }
    let proto = rt.proto_from_ctor(a.new_target, P::IntlListFormat)?;
    let requested = rt.canonical_locales(rt.arg(&a, 0))?;
    let o = rt.opts_object(rt.arg(&a, 1))?;
    rt.opt_matcher(o)?;
    let r = rt.resolve_locale(&requested, &mut []);
    let kind = rt.opt_enum_or(o, "type", &["conjunction", "disjunction", "unit"], "conjunction")?;
    let style = rt.opt_enum_or(o, "style", &["long", "short", "narrow"], "long")?;
    let l = ListFormat { locale: r.locale, node: r.node, spanish: r.data.starts_with("es"), kind, style };
    Ok(Value::obj(rt.intl_object(proto, State::List(Rc::new(l)))))
}

/// StringListFromIterable.
pub(crate) fn string_list(rt: &mut Runtime, v: Value) -> Res<Vec<String>> {
    let mut out = Vec::new();
    if v.is_undefined() {
        return Ok(out);
    }
    let (it, next) = rt.get_iterator(v)?;
    while let Some(item) = rt.iter_step(it, next)? {
        if !item.is_string() {
            let e = rt.type_err("Iterable yielded a non-String value");
            return rt.iter_close_err(it, e);
        }
        let s = rt.to_rust_string(item)?;
        rt.charge(s.len() + 24)?;
        out.push(s);
    }
    Ok(out)
}

/// format (0) y formatToParts (1).
fn list_format(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (which, _) = rt.fn_data(&a);
    let l = this_list(rt, a.this)?;
    let items = string_list(rt, rt.arg(&a, 0))?;
    let parts = l.parts(&items);
    if which == 0 { Ok(rt.str(&join(&parts))) } else { rt.parts_array(&parts, None) }
}

fn list_resolved(rt: &mut Runtime, a: Args) -> Res<Value> {
    let l = this_list(rt, a.this)?;
    let props = [("locale", rt.str(&l.locale)), ("type", rt.str(l.kind)), ("style", rt.str(l.style))];
    rt.plain(&props)
}

// ---- DisplayNames ----

fn this_dn(rt: &mut Runtime, v: Value) -> Res<Rc<DisplayNames>> {
    match rt.intl_state(v) {
        Some(State::Display(d)) => Ok(d.clone()),
        _ => Err(rt.type_err("Intl.DisplayNames method called on incompatible receiver")),
    }
}

fn dn_ctor(rt: &mut Runtime, a: Args) -> Res<Value> {
    if a.new_target.is_empty() {
        return Err(rt.type_err("Constructor Intl.DisplayNames requires 'new'"));
    }
    let proto = rt.proto_from_ctor(a.new_target, P::IntlDisplayNames)?;
    let requested = rt.canonical_locales(rt.arg(&a, 0))?;
    let Some(o) = rt.arg(&a, 1).as_obj() else { return Err(rt.type_err("Options must be an object")) };
    let o = Some(o);
    rt.opt_matcher(o)?;
    let r = rt.resolve_locale(&requested, &mut []);
    let style = rt.opt_enum_or(o, "style", &["narrow", "short", "long"], "long")?;
    let Some(kind) = rt.opt_enum(o, "type", &["language", "region", "script", "currency", "calendar", "dateTimeField"])? else {
        return Err(rt.type_err("Required option \"type\" must be provided"));
    };
    let fallback = rt.opt_enum_or(o, "fallback", &["code", "none"], "code")?;
    let language_display = rt.opt_enum_or(o, "languageDisplay", &["dialect", "standard"], "dialect")?;
    let d = DisplayNames { locale: r.locale, node: r.node, style, kind, fallback, language_display };
    Ok(Value::obj(rt.intl_object(proto, State::Display(Rc::new(d)))))
}

fn dn_of(rt: &mut Runtime, a: Args) -> Res<Value> {
    let d = this_dn(rt, a.this)?;
    let code = rt.to_rust_string(rt.arg(&a, 0))?;
    match d.of(&code) {
        Err(()) => Err(rt.range_err(&format!("Invalid argument to Intl.DisplayNames.prototype.of: {}", code.chars().take(32).collect::<String>()))),
        Ok((_, Some(name))) => Ok(rt.str(&name)),
        Ok((c, None)) => Ok(if d.fallback == "code" { rt.str(&c) } else { Value::UNDEFINED }),
    }
}

fn dn_resolved(rt: &mut Runtime, a: Args) -> Res<Value> {
    let d = this_dn(rt, a.this)?;
    let mut props = vec![("locale", rt.str(&d.locale)), ("style", rt.str(d.style)), ("type", rt.str(d.kind)), ("fallback", rt.str(d.fallback))];
    if d.kind == "language" {
        props.push(("languageDisplay", rt.str(d.language_display)));
    }
    rt.plain(&props)
}

pub(super) fn init(rt: &mut Runtime, intl: ObjId) {
    let p = rt.proto(P::IntlRelativeTimeFormat);
    rt.intl_ctor(intl, "RelativeTimeFormat", 0, rel_ctor, p);
    rt.method_magic(p, "format", 2, rel_format, 0);
    rt.method_magic(p, "formatToParts", 2, rel_format, 1);
    rt.method(p, "resolvedOptions", 0, rel_resolved);
    rt.tag(p, "Intl.RelativeTimeFormat");

    let p = rt.proto(P::IntlListFormat);
    rt.intl_ctor(intl, "ListFormat", 0, list_ctor, p);
    rt.method_magic(p, "format", 1, list_format, 0);
    rt.method_magic(p, "formatToParts", 1, list_format, 1);
    rt.method(p, "resolvedOptions", 0, list_resolved);
    rt.tag(p, "Intl.ListFormat");

    let p = rt.proto(P::IntlDisplayNames);
    rt.intl_ctor(intl, "DisplayNames", 2, dn_ctor, p);
    rt.method(p, "of", 1, dn_of);
    rt.method(p, "resolvedOptions", 0, dn_resolved);
    rt.tag(p, "Intl.DisplayNames");
}
