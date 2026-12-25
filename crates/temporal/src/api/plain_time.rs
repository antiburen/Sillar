//! `Temporal.PlainTime`.

use super::convert::TIME_FIELDS;
use super::options::{Options, UnitValue, check_increment, check_unit, seconds_precision, time_units};
use super::plain_date::make_duration;
use super::{ClassDef, Cx, Func};
use crate::calendar::Calendar;
use crate::diff;
use crate::duration::Internal;
use crate::format::{self, Precision};
use crate::iso::Time;
use crate::num::{RoundingMode, round_to_increment};
use crate::units::Unit;
use crate::{Error, R, Slot, Val};

fn this(cx: &mut Cx<'_>) -> R<Time> {
    match cx.h.slot(cx.this) {
        Some(Slot::Time(t)) => Ok(t),
        _ => Err(Error::type_("this is not a Temporal.PlainTime")),
    }
}

fn make(cx: &mut Cx<'_>, t: Time) -> R<Val> {
    cx.h.create(Slot::Time(t), None)
}

/// RoundTime: redondea dentro de la unidad que contiene a `unit`. Devuelve los dias que sobran.
pub fn round_time(t: Time, increment: u64, unit: Unit, mode: RoundingMode) -> (i64, Time) {
    let ns = t.nanos();
    let base = match unit {
        Unit::Year | Unit::Month | Unit::Week | Unit::Day | Unit::Hour => 0,
        u => {
            let parent = Unit::ALL[u as usize - 1].nanos();
            ns / parent * parent
        }
    };
    let rounded = round_to_increment(ns - base, unit.nanos().saturating_mul(i128::from(increment)), mode);
    Time::from_nanos(base + rounded)
}

/// Los argumentos de hora de un constructor desde `first`.
pub fn constructor_time(cx: &mut Cx<'_>, first: usize) -> R<[f64; 6]> {
    let mut v = [0.0; 6];
    for (i, x) in v.iter_mut().enumerate() {
        *x = cx.integer_or(first + i, 0.0)?;
    }
    Ok(v)
}

fn construct(cx: &mut Cx<'_>) -> R<Val> {
    let v = constructor_time(cx, 0)?;
    let t = Time::regulate(v, true)?;
    cx.h.create(Slot::Time(t), cx.new_target)
}

fn from(cx: &mut Cx<'_>) -> R<Val> {
    let (item, options) = (cx.arg(0), cx.arg(1));
    let t = cx.time_arg(item, options)?;
    make(cx, t)
}

fn compare(cx: &mut Cx<'_>) -> R<Val> {
    let (a, b) = (cx.arg(0), cx.arg(1));
    let none = cx.h.undefined();
    let a = cx.time_arg(a, none)?;
    let b = cx.time_arg(b, none)?;
    Ok(cx.h.number(f64::from(a.cmp(&b) as i8)))
}

fn shift(cx: &mut Cx<'_>, negate: bool) -> R<Val> {
    let t = this(cx)?;
    let arg = cx.arg(0);
    let mut d = cx.duration_arg(arg)?;
    if negate {
        d = d.negated();
    }
    let out = Time::from_nanos(t.nanos() + d.time_nanos()).1;
    make(cx, out)
}

fn add(cx: &mut Cx<'_>) -> R<Val> {
    shift(cx, false)
}

fn subtract(cx: &mut Cx<'_>) -> R<Val> {
    shift(cx, true)
}

/// Las partes de `t` con las que se den en su lugar.
pub fn merge_time(t: Time, parts: [Option<f64>; 6]) -> [f64; 6] {
    let now = [u16::from(t.hour), t.minute.into(), t.second.into(), t.ms, t.us, t.ns];
    std::array::from_fn(|i| parts[i].unwrap_or(f64::from(now[i])))
}

fn with(cx: &mut Cx<'_>) -> R<Val> {
    let t = this(cx)?;
    let (like, options) = (cx.arg(0), cx.arg(1));
    cx.partial_object(like)?;
    let bag = cx.fields(like, Calendar::Iso, TIME_FIELDS, true, false)?;
    let merged = merge_time(t, bag.time);
    let o = cx.options(options)?;
    let reject = cx.overflow(o)?;
    let out = Time::regulate(merged, reject)?;
    make(cx, out)
}

fn difference(cx: &mut Cx<'_>, since: bool) -> R<Val> {
    let t = this(cx)?;
    let (other, options) = (cx.arg(0), cx.arg(1));
    let none = cx.h.undefined();
    let other = cx.time_arg(other, none)?;
    let r = cx.difference_settings(options, since, time_units, Unit::Nanosecond, Unit::Hour)?;
    let time = diff::round_time(other.nanos() - t.nanos(), r.increment, r.smallest, r.mode)?;
    make_duration(cx, Internal { time, ..Internal::default() }, r.largest, since)
}

fn until(cx: &mut Cx<'_>) -> R<Val> {
    difference(cx, false)
}

fn since(cx: &mut Cx<'_>) -> R<Val> {
    difference(cx, true)
}

fn round(cx: &mut Cx<'_>) -> R<Val> {
    let t = this(cx)?;
    let arg = cx.arg(0);
    let o = cx.short_options(arg, "smallestUnit")?;
    let increment = cx.rounding_increment(o)?;
    let mode = cx.rounding_mode(o, RoundingMode::HalfExpand)?;
    let smallest = cx.unit_option(o, "smallestUnit")?;
    let Some(UnitValue::Unit(unit)) = check_unit(smallest, time_units, false)? else {
        return Err(Error::range("smallestUnit is required"));
    };
    check_increment(increment, unit.maximum_increment().unwrap_or(1), false)?;
    let out = round_time(t, increment, unit, mode).1;
    make(cx, out)
}

fn equals(cx: &mut Cx<'_>) -> R<Val> {
    let t = this(cx)?;
    let other = cx.arg(0);
    let none = cx.h.undefined();
    let other = cx.time_arg(other, none)?;
    Ok(cx.h.boolean(t == other))
}

fn to_string(cx: &mut Cx<'_>) -> R<Val> {
    let t = this(cx)?;
    let arg = cx.arg(0);
    let o: Options = cx.options(arg)?;
    let digits = cx.fraction_digits(o)?;
    let mode = cx.rounding_mode(o, RoundingMode::Trunc)?;
    let smallest = cx.unit_option(o, "smallestUnit")?;
    let smallest = match smallest {
        Some(UnitValue::Unit(u)) if !u.is_date() && u != Unit::Hour => Some(u),
        None => None,
        _ => return Err(Error::range("invalid smallestUnit")),
    };
    let p = seconds_precision(smallest, digits);
    let rounded = round_time(t, p.increment, p.unit, mode).1;
    Ok(cx.h.string(&format::time(rounded, p.precision)))
}

fn to_json(cx: &mut Cx<'_>) -> R<Val> {
    let t = this(cx)?;
    Ok(cx.h.string(&format::time(t, Precision::Auto)))
}

fn to_locale_string(cx: &mut Cx<'_>) -> R<Val> {
    this(cx)?;
    let (this, locales, options) = (cx.this, cx.arg(0), cx.arg(1));
    cx.h.locale_string(this, locales, options)
}

fn value_of(_: &mut Cx<'_>) -> R<Val> {
    Err(Error::type_("Do not use Temporal.PlainTime.prototype.valueOf; use Temporal.PlainTime.prototype.compare for comparison."))
}

/// El accesor de una parte de la hora de la que da `$this`.
macro_rules! time_getter {
    ($name:literal, $this:path, $field:ident) => {
        ($name, {
            fn get(cx: &mut $crate::api::Cx<'_>) -> $crate::R<$crate::Val> {
                let t: $crate::iso::Time = $this(cx)?;
                Ok(cx.h.number(f64::from(t.$field)))
            }
            get as $crate::api::Func
        })
    };
}
pub(super) use time_getter;

const GETTERS: &[(&str, Func)] = &[
    time_getter!("hour", this, hour),
    time_getter!("minute", this, minute),
    time_getter!("second", this, second),
    time_getter!("millisecond", this, ms),
    time_getter!("microsecond", this, us),
    time_getter!("nanosecond", this, ns),
];

pub const CLASS: ClassDef = ClassDef {
    name: "PlainTime",
    tag: "Temporal.PlainTime",
    constructor: Some(("PlainTime", 0, construct)),
    statics: &[("from", 1, from), ("compare", 2, compare)],
    methods: &[
        ("add", 1, add),
        ("subtract", 1, subtract),
        ("with", 1, with),
        ("until", 1, until),
        ("since", 1, since),
        ("round", 1, round),
        ("equals", 1, equals),
        ("toLocaleString", 0, to_locale_string),
        ("toString", 0, to_string),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
    ],
    getters: GETTERS,
};
