//! `Temporal.Instant`.

use super::options::{UnitValue, check_increment, check_unit, date_units, seconds_precision, time_units};
use super::{ClassDef, Cx};
use crate::diff::{self, Rounding};
use crate::duration::Duration;
use crate::format::{self, Precision};
use crate::iso::check_instant;
use crate::num::{RoundingMode, round_as_if_positive};
use crate::units::{NS_PER_DAY, Unit};
use crate::zone::TimeZone;
use crate::{Error, R, Slot, Val};

fn this(cx: &mut Cx<'_>) -> R<i128> {
    match cx.h.slot(cx.this) {
        Some(Slot::Instant(ns)) => Ok(ns),
        _ => Err(Error::type_("this is not a Temporal.Instant")),
    }
}

fn make(cx: &mut Cx<'_>, ns: i128) -> R<Val> {
    cx.h.create(Slot::Instant(ns), None)
}

/// TemporalInstantToString.
pub fn to_text(ns: i128, tz: Option<&TimeZone>, precision: Precision) -> R<String> {
    let utc = TimeZone::Offset(0);
    let zone = tz.unwrap_or(&utc);
    let mut s = format::date_time(zone.local(ns)?, precision);
    match tz {
        None => s.push('Z'),
        Some(z) => s.push_str(&format::offset_rounded(z.offset_nanos(ns))),
    }
    Ok(s)
}

/// El argumento de `fromEpochNanoseconds` y del constructor.
fn nanos_arg(cx: &mut Cx<'_>) -> R<i128> {
    let v = cx.arg(0);
    let n = cx.h.to_bigint(v)?.ok_or_else(|| Error::range("instant is outside of supported range"))?;
    check_instant(n)
}

fn construct(cx: &mut Cx<'_>) -> R<Val> {
    let ns = nanos_arg(cx)?;
    cx.h.create(Slot::Instant(ns), cx.new_target)
}

fn from(cx: &mut Cx<'_>) -> R<Val> {
    let item = cx.arg(0);
    let ns = cx.instant_arg(item)?;
    make(cx, ns)
}

fn from_epoch_milliseconds(cx: &mut Cx<'_>) -> R<Val> {
    let v = cx.arg(0);
    let ms = cx.h.to_number(v)?;
    if !ms.is_finite() || ms.fract() != 0.0 {
        return Err(Error::range("epoch milliseconds must be an integer"));
    }
    // Fuera de los limites no hace falta el valor exacto.
    if ms.abs() > 8.64e15 {
        return Err(Error::range("instant is outside of supported range"));
    }
    make(cx, ms as i128 * 1_000_000)
}

fn from_epoch_nanoseconds(cx: &mut Cx<'_>) -> R<Val> {
    let ns = nanos_arg(cx)?;
    make(cx, ns)
}

fn compare(cx: &mut Cx<'_>) -> R<Val> {
    let (a, b) = (cx.arg(0), cx.arg(1));
    let a = cx.instant_arg(a)?;
    let b = cx.instant_arg(b)?;
    Ok(cx.h.number(f64::from(a.cmp(&b) as i8)))
}

fn epoch_milliseconds(cx: &mut Cx<'_>) -> R<Val> {
    let ns = this(cx)?;
    Ok(cx.h.number(ns.div_euclid(1_000_000) as f64))
}

fn epoch_nanoseconds(cx: &mut Cx<'_>) -> R<Val> {
    let ns = this(cx)?;
    cx.h.bigint(ns)
}

fn shift(cx: &mut Cx<'_>, negate: bool) -> R<Val> {
    let ns = this(cx)?;
    let arg = cx.arg(0);
    let mut d: Duration = cx.duration_arg(arg)?;
    if negate {
        d = d.negated();
    }
    if d.largest_unit().is_date() {
        return Err(Error::range("an instant cannot be moved by calendar units or days"));
    }
    let out = diff::add_instant(ns, d.internal_24h()?.time)?;
    make(cx, out)
}

fn add(cx: &mut Cx<'_>) -> R<Val> {
    shift(cx, false)
}

fn subtract(cx: &mut Cx<'_>) -> R<Val> {
    shift(cx, true)
}

fn difference(cx: &mut Cx<'_>, since: bool) -> R<Val> {
    let ns = this(cx)?;
    let (other, options) = (cx.arg(0), cx.arg(1));
    let other = cx.instant_arg(other)?;
    let r = cx.difference_settings(options, since, time_units, Unit::Nanosecond, Unit::Second)?;
    let internal = diff::instants(ns, other, &r)?;
    let d = Duration::from_internal(internal, r.largest)?;
    let d = if since { d.negated() } else { d };
    cx.h.create(Slot::Duration(d), None)
}

fn until(cx: &mut Cx<'_>) -> R<Val> {
    difference(cx, false)
}

fn since(cx: &mut Cx<'_>) -> R<Val> {
    difference(cx, true)
}

impl Cx<'_> {
    /// GetDifferenceSettings. `allowed` dice las unidades del grupo del tipo; `fallback` es la
    /// menor por defecto y `floor` la mayor por defecto minima.
    pub fn difference_settings(&mut self, options: Val, since: bool, allowed: fn(Unit) -> bool, fallback: Unit, floor: Unit) -> R<Rounding> {
        let o = self.options(options)?;
        let largest = self.unit_option(o, "largestUnit")?;
        let increment = self.rounding_increment(o)?;
        let mut mode = self.rounding_mode(o, RoundingMode::Trunc)?;
        let smallest = self.unit_option(o, "smallestUnit")?;
        let largest = check_unit(largest, allowed, true)?;
        if since {
            mode = mode.negate();
        }
        let smallest = match check_unit(smallest, allowed, false)? {
            Some(UnitValue::Unit(u)) => u,
            _ => fallback,
        };
        let default = floor.larger(smallest);
        let largest = match largest {
            Some(UnitValue::Unit(u)) => u,
            _ => default,
        };
        if largest.larger(smallest) != largest {
            return Err(Error::range("largestUnit must be larger than smallestUnit"));
        }
        if let Some(max) = smallest.maximum_increment() {
            check_increment(increment, max, false)?;
        }
        Ok(Rounding { largest, smallest, increment, mode })
    }
}

/// El maximo de `round` de instantes: unidades por dia.
fn per_day(u: Unit) -> u64 {
    (NS_PER_DAY / u.nanos()) as u64
}

fn round(cx: &mut Cx<'_>) -> R<Val> {
    let ns = this(cx)?;
    let arg = cx.arg(0);
    let o = cx.short_options(arg, "smallestUnit")?;
    let increment = cx.rounding_increment(o)?;
    let mode = cx.rounding_mode(o, RoundingMode::HalfExpand)?;
    let smallest = cx.unit_option(o, "smallestUnit")?;
    let Some(UnitValue::Unit(unit)) = check_unit(smallest, time_units, false)? else {
        return Err(Error::range("smallestUnit is required"));
    };
    check_increment(increment, per_day(unit), true)?;
    let out = round_as_if_positive(ns, unit.nanos() * i128::from(increment), mode);
    make(cx, out)
}

fn equals(cx: &mut Cx<'_>) -> R<Val> {
    let ns = this(cx)?;
    let other = cx.arg(0);
    let other = cx.instant_arg(other)?;
    Ok(cx.h.boolean(ns == other))
}

fn to_string(cx: &mut Cx<'_>) -> R<Val> {
    let ns = this(cx)?;
    let arg = cx.arg(0);
    let o = cx.options(arg)?;
    let digits = cx.fraction_digits(o)?;
    let mode = cx.rounding_mode(o, RoundingMode::Trunc)?;
    let smallest = cx.unit_option(o, "smallestUnit")?;
    let zone = cx.option(o, "timeZone")?;
    let smallest = match smallest {
        Some(UnitValue::Unit(u)) if !date_units(u) && u != Unit::Hour => Some(u),
        None => None,
        _ => return Err(Error::range("invalid smallestUnit")),
    };
    let tz = if cx.is_undefined(zone) { None } else { Some(cx.zone_from(zone)?) };
    let p = seconds_precision(smallest, digits);
    let rounded = round_as_if_positive(ns, p.unit.nanos() * i128::from(p.increment), mode);
    let s = to_text(rounded, tz.as_ref(), p.precision)?;
    Ok(cx.h.string(&s))
}

fn to_json(cx: &mut Cx<'_>) -> R<Val> {
    let ns = this(cx)?;
    let s = to_text(ns, None, Precision::Auto)?;
    Ok(cx.h.string(&s))
}

fn to_locale_string(cx: &mut Cx<'_>) -> R<Val> {
    this(cx)?;
    let (this, locales, options) = (cx.this, cx.arg(0), cx.arg(1));
    cx.h.locale_string(this, locales, options)
}

fn value_of(_: &mut Cx<'_>) -> R<Val> {
    Err(Error::type_("Do not use Temporal.Instant.prototype.valueOf; use Temporal.Instant.prototype.compare for comparison."))
}

fn to_zoned(cx: &mut Cx<'_>) -> R<Val> {
    let ns = this(cx)?;
    let v = cx.arg(0);
    let tz = cx.zone_from(v)?;
    cx.h.create(Slot::Zoned(ns, tz, crate::Calendar::Iso), None)
}

pub const CLASS: ClassDef = ClassDef {
    name: "Instant",
    tag: "Temporal.Instant",
    constructor: Some(("Instant", 1, construct)),
    statics: &[
        ("from", 1, from),
        ("fromEpochMilliseconds", 1, from_epoch_milliseconds),
        ("fromEpochNanoseconds", 1, from_epoch_nanoseconds),
        ("compare", 2, compare),
    ],
    methods: &[
        ("add", 1, add),
        ("subtract", 1, subtract),
        ("until", 1, until),
        ("since", 1, since),
        ("round", 1, round),
        ("equals", 1, equals),
        ("toLocaleString", 0, to_locale_string),
        ("toString", 0, to_string),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
        ("toZonedDateTimeISO", 1, to_zoned),
    ],
    getters: &[("epochMilliseconds", epoch_milliseconds), ("epochNanoseconds", epoch_nanoseconds)],
};
