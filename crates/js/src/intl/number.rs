//! `Intl.NumberFormat`, sobre el formato de `sillar_intl::number`: las opciones y los objetos.

use super::data;
use super::*;
pub(crate) use sillar_intl::number::{Dec, Digits, Mode, NumberFormat, UNITS};
use sillar_intl::number::{RoundingType, is_unit};

const MODES: [&str; 9] = ["ceil", "floor", "expand", "trunc", "halfCeil", "halfFloor", "halfExpand", "halfTrunc", "halfEven"];
const MODE_VALUES: [Mode; 9] =
    [Mode::Ceil, Mode::Floor, Mode::Expand, Mode::Trunc, Mode::HalfCeil, Mode::HalfFloor, Mode::HalfExpand, Mode::HalfTrunc, Mode::HalfEven];

/// Propiedades para `resolvedOptions`, en orden.
type Props = Vec<(&'static str, Value)>;

/// SetNumberFormatDigitOptions.
pub(crate) fn read_digits(rt: &mut Runtime, o: Option<ObjId>, mnfd_default: u32, mxfd_default: u32, compact: bool) -> Res<Digits> {
    let mnid = rt.opt_num(o, "minimumIntegerDigits", 1.0, 21.0)?.unwrap_or(1.0);
    let mnfd = rt.opt_get(o, "minimumFractionDigits")?;
    let mxfd = rt.opt_get(o, "maximumFractionDigits")?;
    let mnsd = rt.opt_get(o, "minimumSignificantDigits")?;
    let mxsd = rt.opt_get(o, "maximumSignificantDigits")?;
    let inc = rt.opt_num(o, "roundingIncrement", 1.0, 5000.0)?.unwrap_or(1.0) as u32;
    if ![1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000].contains(&inc) {
        return Err(rt.range_err("roundingIncrement value is out of range"));
    }
    let mode = rt.opt_enum_or(o, "roundingMode", &MODES, "halfExpand")?;
    let mode = MODE_VALUES[MODES.iter().position(|m| *m == mode).unwrap_or(6)];
    let priority = rt.opt_enum_or(o, "roundingPriority", &["auto", "morePrecision", "lessPrecision"], "auto")?;
    let strip = rt.opt_enum_or(o, "trailingZeroDisplay", &["auto", "stripIfInteger"], "auto")? == "stripIfInteger";
    let mxfd_default = if inc != 1 { mnfd_default } else { mxfd_default };
    let has_sd = !mnsd.is_undefined() || !mxsd.is_undefined();
    let has_fd = !mnfd.is_undefined() || !mxfd.is_undefined();
    let (mut need_sd, mut need_fd) = (true, true);
    if priority == "auto" {
        need_sd = has_sd;
        if need_sd || (!has_fd && compact) {
            need_fd = false;
        }
    }
    let mut d = Digits {
        min_int: mnid as u32,
        min_frac: 0,
        max_frac: 0,
        min_sig: 1,
        max_sig: 21,
        kind: RoundingType::Fraction,
        mode,
        inc,
        strip_if_integer: strip,
        priority,
    };
    if need_sd && has_sd {
        d.min_sig = rt.num_option(mnsd, 1.0, 21.0, "minimumSignificantDigits")?.unwrap_or(1.0) as u32;
        d.max_sig = rt.num_option(mxsd, d.min_sig as f64, 21.0, "maximumSignificantDigits")?.unwrap_or(21.0) as u32;
    }
    if need_fd {
        if has_fd {
            let mn = rt.num_option(mnfd, 0.0, 100.0, "minimumFractionDigits")?;
            let mx = rt.num_option(mxfd, 0.0, 100.0, "maximumFractionDigits")?;
            match (mn, mx) {
                (None, Some(mx)) => {
                    d.max_frac = mx as u32;
                    d.min_frac = mnfd_default.min(d.max_frac);
                }
                (Some(mn), None) => {
                    d.min_frac = mn as u32;
                    d.max_frac = mxfd_default.max(d.min_frac);
                }
                (Some(mn), Some(mx)) => {
                    if mn > mx {
                        return Err(rt.range_err("maximumFractionDigits value is out of range"));
                    }
                    d.min_frac = mn as u32;
                    d.max_frac = mx as u32;
                }
                (None, None) => {}
            }
        } else {
            d.min_frac = mnfd_default;
            d.max_frac = mxfd_default;
        }
    }
    if !need_sd && !need_fd {
        d.min_frac = 0;
        d.max_frac = 0;
        d.min_sig = 1;
        d.max_sig = 2;
        d.kind = RoundingType::More;
        d.priority = "morePrecision";
    } else if priority == "morePrecision" {
        d.kind = RoundingType::More;
    } else if priority == "lessPrecision" {
        d.kind = RoundingType::Less;
    } else if has_sd {
        d.kind = RoundingType::Significant;
    }
    if inc != 1 {
        if d.kind != RoundingType::Fraction {
            return Err(rt.type_err("roundingIncrement requires fraction digit rounding"));
        }
        if d.max_frac != d.min_frac {
            return Err(rt.range_err("roundingIncrement requires equal minimum and maximum fraction digits"));
        }
    }
    Ok(d)
}
/// Propiedades de `resolvedOptions`: primero las de cifras, luego las de redondeo.
pub(crate) fn digits_props(digits: &Digits, rt: &mut Runtime) -> (Props, Props) {
    let mut a = vec![("minimumIntegerDigits", Value::number(digits.min_int as f64))];
    if digits.kind != RoundingType::Significant {
        a.push(("minimumFractionDigits", Value::number(digits.min_frac as f64)));
        a.push(("maximumFractionDigits", Value::number(digits.max_frac as f64)));
    }
    if digits.kind != RoundingType::Fraction {
        a.push(("minimumSignificantDigits", Value::number(digits.min_sig as f64)));
        a.push(("maximumSignificantDigits", Value::number(digits.max_sig as f64)));
    }
    let mode = MODES[MODE_VALUES.iter().position(|m| *m == digits.mode).unwrap_or(6)];
    let b = vec![
        ("roundingIncrement", Value::number(digits.inc as f64)),
        ("roundingMode", rt.str(mode)),
        ("roundingPriority", rt.str(digits.priority)),
        ("trailingZeroDisplay", rt.str(if digits.strip_if_integer { "stripIfInteger" } else { "auto" })),
    ];
    (a, b)
}

/// ToIntlMathematicalValue.
pub(crate) fn to_dec(rt: &mut Runtime, v: Value) -> Res<Dec> {
    let p = rt.to_primitive(v, 1)?;
    match p.v() {
        V::Big(b) => {
            let big = rt.big(b).clone();
            rt.work(big.mag.len() * big.mag.len())?;
            let s = big.to_string_radix(10);
            let (neg, body) = match s.strip_prefix('-') {
                Some(r) => (true, r),
                None => (false, s.as_str()),
            };
            Ok(Dec::parse(body, neg).unwrap_or_else(Dec::nan))
        }
        V::Str(_) => {
            let s = rt.to_rust_string(p)?;
            rt.work(s.len())?;
            Ok(Dec::from_js_string(&s))
        }
        _ => Ok(Dec::from_f64(rt.to_number(p)?)),
    }
}

pub(crate) fn create(rt: &mut Runtime, locales: Value, options: Value) -> Res<NumberFormat> {
    let requested = rt.canonical_locales(locales)?;
    let o = rt.coerce_opts(options)?;
    rt.opt_matcher(o)?;
    let nu = rt.opt_string(o, "numberingSystem")?;
    if let Some(n) = &nu
        && !locale::is_type(n)
    {
        return Err(rt.range_err("Invalid numberingSystem"));
    }
    let mut keys = [KeyReq::new("nu", &["latn"], nu)];
    let r = rt.resolve_locale(&requested, &mut keys);
    let style = rt.opt_enum_or(o, "style", &["decimal", "percent", "currency", "unit"], "decimal")?;
    let currency = rt.opt_string(o, "currency")?;
    if let Some(c) = &currency
        && !(c.len() == 3 && c.bytes().all(|b| b.is_ascii_alphabetic()))
    {
        return Err(rt.range_err("Invalid currency code"));
    }
    if style == "currency" && currency.is_none() {
        return Err(rt.type_err("Currency code is required with currency style."));
    }
    let currency_display = rt.opt_enum_or(o, "currencyDisplay", &["code", "symbol", "narrowSymbol", "name"], "symbol")?;
    let currency_sign = rt.opt_enum_or(o, "currencySign", &["standard", "accounting"], "standard")?;
    let unit = rt.opt_string(o, "unit")?;
    if let Some(u) = &unit
        && !is_unit(u)
    {
        return Err(rt.range_err("Invalid unit argument"));
    }
    if style == "unit" && unit.is_none() {
        return Err(rt.type_err("Unit is required with unit style."));
    }
    let unit_display = rt.opt_enum_or(o, "unitDisplay", &["short", "narrow", "long"], "short")?;
    let notation = rt.opt_enum_or(o, "notation", &["standard", "scientific", "engineering", "compact"], "standard")?;
    let currency = currency.map(|c| c.to_ascii_uppercase()).unwrap_or_default();
    let (mnfd, mxfd) = if style == "currency" && notation == "standard" {
        let d = data::table("curfrac").get_str(&currency).and_then(|s| s.parse().ok()).unwrap_or(2);
        (d, d)
    } else {
        (0, if style == "percent" { 0 } else { 3 })
    };
    let d = read_digits(rt, o, mnfd, mxfd, notation == "compact")?;
    let compact_display = rt.opt_enum_or(o, "compactDisplay", &["short", "long"], "short")?;
    let default_grouping = if notation == "compact" { "min2" } else { "auto" };
    let g = rt.opt_get(o, "useGrouping")?;
    let use_grouping = if g.is_undefined() {
        default_grouping
    } else if g == Value::TRUE {
        "always"
    } else if g == Value::FALSE || !rt.truthy(g) {
        "false"
    } else {
        let s = rt.to_rust_string(g)?;
        match s.as_str() {
            "min2" => "min2",
            "auto" => "auto",
            "always" => "always",
            "true" | "false" => default_grouping,
            _ => return Err(rt.range_err("Value out of range for Intl option useGrouping")),
        }
    };
    let sign_display = rt.opt_enum_or(o, "signDisplay", &["auto", "never", "always", "exceptZero", "negative"], "auto")?;
    Ok(NumberFormat {
        locale: r.locale,
        node: r.node,
        data: r.data,
        style,
        currency,
        currency_display,
        currency_sign,
        unit: unit.unwrap_or_default(),
        unit_display,
        notation,
        compact_display,
        use_grouping,
        sign_display,
        d,
    })
}

/// Formato decimal por defecto de un idioma, para usos internos.
pub(crate) fn plain(r: &Resolved) -> NumberFormat {
    NumberFormat {
        locale: r.locale.clone(),
        node: r.node,
        data: r.data,
        style: "decimal",
        currency: String::new(),
        currency_display: "symbol",
        currency_sign: "standard",
        unit: String::new(),
        unit_display: "short",
        notation: "standard",
        compact_display: "short",
        use_grouping: "auto",
        sign_display: "auto",
        d: Digits::default_for(3),
    }
}

fn this_nf(rt: &mut Runtime, v: Value) -> Res<Rc<NumberFormat>> {
    match rt.intl_state(v) {
        Some(State::Number(n)) => Ok(n.clone()),
        _ => Err(rt.type_err("Intl.NumberFormat method called on incompatible receiver")),
    }
}

fn ctor(rt: &mut Runtime, a: Args) -> Res<Value> {
    let proto = rt.proto_from_ctor(a.new_target, P::IntlNumberFormat)?;
    let nf = create(rt, rt.arg(&a, 0), rt.arg(&a, 1))?;
    Ok(Value::obj(rt.intl_object(proto, State::Number(Rc::new(nf)))))
}

fn format_bound(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (_, this) = rt.fn_data(&a);
    let nf = this_nf(rt, this)?;
    let x = to_dec(rt, rt.arg(&a, 0))?;
    rt.work(x.digits.len() + 16)?;
    Ok(rt.str(&nf.format(&x)))
}

fn format_getter(rt: &mut Runtime, a: Args) -> Res<Value> {
    this_nf(rt, a.this)?;
    rt.bound_fn(a.this, 1, format_bound)
}

fn format_to_parts(rt: &mut Runtime, a: Args) -> Res<Value> {
    let nf = this_nf(rt, a.this)?;
    let x = to_dec(rt, rt.arg(&a, 0))?;
    rt.work(x.digits.len() + 16)?;
    rt.parts_array(&nf.parts(&x), None)
}

/// formatRange (0) y formatRangeToParts (1).
fn format_range(rt: &mut Runtime, a: Args) -> Res<Value> {
    let (which, _) = rt.fn_data(&a);
    let nf = this_nf(rt, a.this)?;
    let (s, e) = (rt.arg(&a, 0), rt.arg(&a, 1));
    if s.is_undefined() || e.is_undefined() {
        return Err(rt.type_err("start and end are required"));
    }
    let x = to_dec(rt, s)?;
    let y = to_dec(rt, e)?;
    if x.is_nan() || y.is_nan() {
        return Err(rt.range_err("Invalid number range"));
    }
    rt.work(x.digits.len() + y.digits.len() + 32)?;
    let (parts, src) = nf.range_parts(&x, &y);
    if which == 0 { Ok(rt.str(&join(&parts))) } else { rt.parts_array(&parts, Some(("source", &src))) }
}

fn resolved_options(rt: &mut Runtime, a: Args) -> Res<Value> {
    let nf = this_nf(rt, a.this)?;
    let mut props = vec![("locale", rt.str(&nf.locale)), ("numberingSystem", rt.str("latn")), ("style", rt.str(nf.style))];
    if nf.style == "currency" {
        props.push(("currency", rt.str(&nf.currency)));
        props.push(("currencyDisplay", rt.str(nf.currency_display)));
        props.push(("currencySign", rt.str(nf.currency_sign)));
    }
    if nf.style == "unit" {
        props.push(("unit", rt.str(&nf.unit)));
        props.push(("unitDisplay", rt.str(nf.unit_display)));
    }
    let (digits, rounding) = digits_props(&nf.d, rt);
    props.extend(digits);
    props.push(("useGrouping", if nf.use_grouping == "false" { Value::FALSE } else { rt.str(nf.use_grouping) }));
    props.push(("notation", rt.str(nf.notation)));
    if nf.notation == "compact" {
        props.push(("compactDisplay", rt.str(nf.compact_display)));
    }
    props.push(("signDisplay", rt.str(nf.sign_display)));
    props.extend(rounding);
    rt.plain(&props)
}

/// `Number.prototype.toLocaleString` y `BigInt.prototype.toLocaleString`.
pub(crate) fn to_locale_string(rt: &mut Runtime, x: Value, locales: Value, options: Value) -> Res<Value> {
    let nf = rt.intl_cached(3, locales, options, create)?;
    let d = to_dec(rt, x)?;
    rt.work(d.digits.len() + 16)?;
    Ok(rt.str(&nf.format(&d)))
}

pub(super) fn init(rt: &mut Runtime, intl: ObjId) {
    let p = rt.proto(P::IntlNumberFormat);
    rt.intl_ctor(intl, "NumberFormat", 0, ctor, p);
    rt.getter(p, "format", format_getter);
    rt.method(p, "formatToParts", 1, format_to_parts);
    rt.method_magic(p, "formatRange", 2, format_range, 0);
    rt.method_magic(p, "formatRangeToParts", 2, format_range, 1);
    rt.method(p, "resolvedOptions", 0, resolved_options);
    rt.tag(p, "Intl.NumberFormat");
}
