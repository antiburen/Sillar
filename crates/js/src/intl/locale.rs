//! `Intl.Locale`, sobre las etiquetas de `rsm_intl::locale`.

use super::*;
pub(crate) use rsm_intl::locale::{Tag, canonical, is_type};
use rsm_intl::locale::{is_lang, is_region, is_script, is_variant, title};

fn this_tag(rt: &mut Runtime, v: Value) -> Res<Rc<Tag>> {
    match rt.intl_state(v) {
        Some(State::Locale(t)) => Ok(t.clone()),
        _ => Err(rt.type_err("Intl.Locale method called on incompatible receiver")),
    }
}

fn locale_ctor(rt: &mut Runtime, a: Args) -> Res<Value> {
    if a.new_target.is_empty() {
        return Err(rt.type_err("Constructor Intl.Locale requires 'new'"));
    }
    let proto = rt.proto_from_ctor(a.new_target, P::IntlLocale)?;
    let tag = rt.arg(&a, 0);
    if !tag.is_string() && !tag.is_object() {
        return Err(rt.type_err("First argument to Intl.Locale constructor can't be empty or missing"));
    }
    let text = match rt.intl_state(tag) {
        Some(State::Locale(t)) => t.to_string(),
        _ => rt.to_rust_string(tag)?,
    };
    let opts = rt.coerce_opts(rt.arg(&a, 1))?;
    let Some(mut t) = Tag::parse(&text) else {
        return Err(rt.range_err(&format!("Incorrect locale information provided: {}", text.chars().take(64).collect::<String>())));
    };
    t.canonicalize();
    let lang = rt.opt_string(opts, "language")?;
    if let Some(l) = &lang {
        if !is_lang(l) {
            return Err(rt.range_err("Incorrect locale information provided"));
        }
        t.lang = l.to_ascii_lowercase();
    }
    if let Some(s) = rt.opt_string(opts, "script")? {
        if !is_script(&s) {
            return Err(rt.range_err("Incorrect locale information provided"));
        }
        t.script = title(&s);
    }
    if let Some(r) = rt.opt_string(opts, "region")? {
        if !is_region(&r) {
            return Err(rt.range_err("Incorrect locale information provided"));
        }
        t.region = r.to_ascii_uppercase();
    }
    if let Some(v) = rt.opt_string(opts, "variants")? {
        let list: Vec<String> = v.split('-').map(|p| p.to_ascii_lowercase()).collect();
        let dup = list.iter().enumerate().any(|(i, p)| list[..i].contains(p));
        if v.is_empty() || dup || !list.iter().all(|p| is_variant(p)) {
            return Err(rt.range_err("Incorrect locale information provided"));
        }
        t.variants = list;
    }
    t.canonicalize();
    for (name, key) in [("calendar", "ca"), ("collation", "co"), ("firstDayOfWeek", "fw")] {
        if let Some(mut v) = rt.opt_string(opts, name)? {
            if key == "fw" {
                v = locale_info::weekday_name(&v).to_string();
            }
            if !is_type(&v) {
                return Err(rt.range_err(&format!("Invalid {name}")));
            }
            t.set_keyword(key, &v.to_ascii_lowercase());
        }
    }
    let hc = rt.opt_enum(opts, "hourCycle", &["h11", "h12", "h23", "h24"])?;
    if let Some(v) = hc {
        t.set_keyword("hc", v);
    }
    let kf = rt.opt_enum(opts, "caseFirst", &["upper", "lower", "false"])?;
    if let Some(v) = kf {
        t.set_keyword("kf", v);
    }
    if let Some(b) = rt.opt_bool(opts, "numeric")? {
        t.set_keyword("kn", if b { "true" } else { "false" });
    }
    if let Some(v) = rt.opt_string(opts, "numberingSystem")? {
        if !is_type(&v) {
            return Err(rt.range_err("Invalid numberingSystem"));
        }
        t.set_keyword("nu", &v.to_ascii_lowercase());
    }
    t.canonicalize();
    Ok(Value::obj(rt.intl_object(proto, State::Locale(Rc::new(t)))))
}

/// maximize (0), minimize (1), toString (2).
fn locale_method(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (which, _) = rt.fn_data(&a);
    let t = this_tag(rt, a.this)?;
    if which == 2 {
        return Ok(rt.str(&t.to_string()));
    }
    let mut n = (*t).clone();
    if which == 0 {
        n.maximize();
    } else {
        n.minimize();
    }
    let proto = Value::obj(rt.proto(P::IntlLocale));
    Ok(Value::obj(rt.intl_object(proto, State::Locale(Rc::new(n)))))
}

/// baseName (0), calendar (1), caseFirst (2), collation (3), hourCycle (4), numeric (5),
/// numberingSystem (6), language (7), script (8), region (9), variants (10), firstDayOfWeek (11).
fn locale_getter(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (which, _) = rt.fn_data(&a);
    let t = this_tag(rt, a.this)?;
    let opt = |rt: &mut Runtime, s: &str| if s.is_empty() { Value::UNDEFINED } else { rt.str(s) };
    let kw = |rt: &mut Runtime, k: &str| match t.keyword(k) {
        Some(v) => rt.str(v),
        None => Value::UNDEFINED,
    };
    Ok(match which {
        0 => rt.str(&t.base_name()),
        1 => kw(rt, "ca"),
        2 => kw(rt, "kf"),
        3 => kw(rt, "co"),
        4 => kw(rt, "hc"),
        5 => Value::boolean(matches!(t.keyword("kn"), Some("" | "true"))),
        6 => kw(rt, "nu"),
        7 => rt.str(&t.lang),
        8 => opt(rt, &t.script),
        9 => opt(rt, &t.region),
        10 => opt(rt, &t.variants.join("-")),
        _ => kw(rt, "fw"),
    })
}

fn locale_info_method(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (which, _) = rt.fn_data(&a);
    let t = this_tag(rt, a.this)?;
    locale_info::info(rt, which, &t)
}

pub(super) fn init(rt: &mut Runtime, intl: ObjId) {
    let p = rt.proto(P::IntlLocale);
    rt.intl_ctor(intl, "Locale", 1, locale_ctor, p);
    for (i, n) in ["maximize", "minimize", "toString"].into_iter().enumerate() {
        rt.method_magic(p, n, 0, locale_method, i as i32);
    }
    let getters = [
        "baseName",
        "calendar",
        "caseFirst",
        "collation",
        "hourCycle",
        "numeric",
        "numberingSystem",
        "language",
        "script",
        "region",
        "variants",
        "firstDayOfWeek",
    ];
    for (i, n) in getters.into_iter().enumerate() {
        rt.getter_magic(p, n, locale_getter, i as i32);
    }
    for (i, n) in locale_info::NAMES.into_iter().enumerate() {
        rt.method_magic(p, n, 0, locale_info_method, i as i32);
    }
    rt.tag(p, "Intl.Locale");
}
