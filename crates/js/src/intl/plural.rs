//! `Intl.PluralRules`, sobre las reglas de `sillar_intl::plural`.

use super::data;
use super::number::{self, Dec, NumberFormat, digits_props, read_digits};
use super::*;
use sillar_intl::plural::ORDER;
pub(crate) use sillar_intl::plural::{categories, category};

pub(crate) struct PluralRules {
    pub ordinal: bool,
    pub nf: NumberFormat,
}

impl PluralRules {
    pub fn select(&self, x: &Dec) -> &'static str {
        if x.special != 0 {
            return "other";
        }
        category(self.nf.data, self.ordinal, &self.nf.operands(x))
    }
}

fn this_pr(rt: &mut Runtime, v: Value) -> Res<Rc<PluralRules>> {
    match rt.intl_state(v) {
        Some(State::Plural(p)) => Ok(p.clone()),
        _ => Err(rt.type_err("Intl.PluralRules method called on incompatible receiver")),
    }
}

fn ctor(rt: &mut Runtime, a: Args) -> Res<Value> {
    if a.new_target.is_empty() {
        return Err(rt.type_err("Constructor Intl.PluralRules requires 'new'"));
    }
    let proto = rt.proto_from_ctor(a.new_target, P::IntlPluralRules)?;
    let requested = rt.canonical_locales(rt.arg(&a, 0))?;
    let o = rt.coerce_opts(rt.arg(&a, 1))?;
    rt.opt_matcher(o)?;
    let ordinal = rt.opt_enum_or(o, "type", &["cardinal", "ordinal"], "cardinal")? == "ordinal";
    let notation = rt.opt_enum_or(o, "notation", &["standard", "scientific", "engineering", "compact"], "standard")?;
    let compact_display = rt.opt_enum_or(o, "compactDisplay", &["short", "long"], "short")?;
    let d = read_digits(rt, o, 0, 3, notation == "compact")?;
    let r = rt.resolve_locale(&requested, &mut []);
    let mut nf = number::plain(&r);
    nf.locale = rt.without_region(nf.locale, &["pt-PT"]);
    nf.notation = notation;
    nf.compact_display = compact_display;
    nf.d = d;
    Ok(Value::obj(rt.intl_object(proto, State::Plural(Rc::new(PluralRules { ordinal, nf })))))
}

fn select(rt: &mut Runtime, a: Args) -> Res<Value> {
    let p = this_pr(rt, a.this)?;
    let n = rt.to_number(rt.arg(&a, 0))?;
    Ok(rt.str(p.select(&Dec::from_f64(n))))
}

fn select_range(rt: &mut Runtime, a: Args) -> Res<Value> {
    let p = this_pr(rt, a.this)?;
    let (s, e) = (rt.arg(&a, 0), rt.arg(&a, 1));
    if s.is_undefined() || e.is_undefined() {
        return Err(rt.type_err("start and end are required"));
    }
    let x = rt.to_number(s)?;
    let y = rt.to_number(e)?;
    if x.is_nan() || y.is_nan() {
        return Err(rt.range_err("Invalid number range"));
    }
    let (a_cat, b_cat) = (p.select(&Dec::from_f64(x)), p.select(&Dec::from_f64(y)));
    let t = data::table("plr");
    let ranges = t.get_str(p.nf.data).or_else(|| t.get_str(p.nf.data.split('-').next().unwrap_or(""))).unwrap_or("");
    let key = format!("{a_cat}+{b_cat}=");
    let cat = ranges.split(';').find_map(|r| r.strip_prefix(key.as_str())).unwrap_or(b_cat);
    let cat = ORDER.iter().find(|c| **c == cat).copied().unwrap_or("other");
    Ok(rt.str(cat))
}

fn resolved_options(rt: &mut Runtime, a: Args) -> Res<Value> {
    let p = this_pr(rt, a.this)?;
    let mut props =
        vec![("locale", rt.str(&p.nf.locale)), ("type", rt.str(if p.ordinal { "ordinal" } else { "cardinal" })), ("notation", rt.str(p.nf.notation))];
    if p.nf.notation == "compact" {
        props.push(("compactDisplay", rt.str(p.nf.compact_display)));
    }
    let (digits, rounding) = digits_props(&p.nf.d, rt);
    props.extend(digits);
    let cats: Vec<String> = categories(p.nf.data, p.ordinal).iter().map(|s| s.to_string()).collect();
    props.push(("pluralCategories", rt.str_array(&cats)));
    props.extend(rounding);
    rt.plain(&props)
}

pub(super) fn init(rt: &mut Runtime, intl: ObjId) {
    let p = rt.proto(P::IntlPluralRules);
    rt.intl_ctor(intl, "PluralRules", 0, ctor, p);
    rt.method(p, "select", 1, select);
    rt.method(p, "selectRange", 2, select_range);
    rt.method(p, "resolvedOptions", 0, resolved_options);
    rt.tag(p, "Intl.PluralRules");
}
