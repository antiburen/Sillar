//! `Intl.Collator` y `localeCompare`, sobre la colacion de `sillar_intl::collator`.

use super::*;
pub(crate) use sillar_intl::collator::Collator;
use std::cmp::Ordering;

/// Crea el estado a partir de `locales` y `options`.
pub(crate) fn create(rt: &mut Runtime, locales: Value, options: Value) -> Res<Collator> {
    let requested = rt.canonical_locales(locales)?;
    let opts = rt.coerce_opts(options)?;
    let usage = rt.opt_enum_or(opts, "usage", &["sort", "search"], "sort")?;
    rt.opt_matcher(opts)?;
    if let Some(c) = rt.opt_string(opts, "collation")?
        && !locale::is_type(&c)
    {
        return Err(rt.range_err("Invalid collation"));
    }
    let numeric = rt.opt_bool(opts, "numeric")?.map(|b| if b { "true" } else { "false" }.to_string());
    let case_first = rt.opt_enum(opts, "caseFirst", &["upper", "lower", "false"])?.map(str::to_string);
    let mut keys =
        [KeyReq::new("co", &["default"], None), KeyReq::new("kn", &["false", "true"], numeric), KeyReq::new("kf", &["false", "lower", "upper"], case_first)];
    let r = rt.resolve_locale(&requested, &mut keys);
    let sensitivity = rt.opt_enum_or(opts, "sensitivity", &["base", "accent", "case", "variant"], "variant")?;
    let ignore_punctuation = rt.opt_bool(opts, "ignorePunctuation")?.unwrap_or(false);
    Ok(Collator {
        locale: rt.without_region(r.locale, &["en-US"]),
        usage,
        sensitivity,
        ignore_punctuation,
        numeric: keys[1].value == "true",
        case_first: keys[2].value,
        enye: r.node.get_str("col.t") == Some("n"),
    })
}

fn this_collator(rt: &mut Runtime, v: Value) -> Res<Rc<Collator>> {
    match rt.intl_state(v) {
        Some(State::Collator(c)) => Ok(c.clone()),
        _ => Err(rt.type_err("Intl.Collator method called on incompatible receiver")),
    }
}

fn ctor(rt: &mut Runtime, a: Args) -> Res<Value> {
    let proto = rt.proto_from_ctor(a.new_target, P::IntlCollator)?;
    let c = create(rt, rt.arg(&a, 0), rt.arg(&a, 1))?;
    Ok(Value::obj(rt.intl_object(proto, State::Collator(Rc::new(c)))))
}

fn compare_bound(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (_, this) = rt.fn_data(&a);
    let c = this_collator(rt, this)?;
    let x = rt.to_str(rt.arg(&a, 0))?;
    let y = rt.to_str(rt.arg(&a, 1))?;
    rt.work((x.len() + y.len()) * 4)?;
    Ok(Value::int(c.compare(&x, &y) as i32))
}

fn compare_getter(rt: &mut Runtime, a: Args) -> Res<Value> {
    this_collator(rt, a.this)?;
    rt.bound_fn(a.this, 2, compare_bound)
}

fn resolved_options(rt: &mut Runtime, a: Args) -> Res<Value> {
    let c = this_collator(rt, a.this)?;
    let props = [
        ("locale", rt.str(&c.locale)),
        ("usage", rt.str(c.usage)),
        ("sensitivity", rt.str(c.sensitivity)),
        ("ignorePunctuation", Value::boolean(c.ignore_punctuation)),
        ("collation", rt.str("default")),
        ("numeric", Value::boolean(c.numeric)),
        ("caseFirst", rt.str(c.case_first)),
    ];
    rt.plain(&props)
}

/// `String.prototype.localeCompare`.
pub(crate) fn locale_compare(rt: &mut Runtime, s: &Str, that: &Str, locales: Value, options: Value) -> Res<Ordering> {
    let c = rt.intl_cached(4, locales, options, create)?;
    rt.work((s.len() + that.len()) * 4)?;
    Ok(c.compare(s, that))
}

pub(super) fn init(rt: &mut Runtime, intl: ObjId) {
    let p = rt.proto(P::IntlCollator);
    rt.intl_ctor(intl, "Collator", 0, ctor, p);
    rt.getter(p, "compare", compare_getter);
    rt.method(p, "resolvedOptions", 0, resolved_options);
    rt.tag(p, "Intl.Collator");
}
