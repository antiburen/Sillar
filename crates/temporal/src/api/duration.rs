//! `Temporal.Duration`.

use super::convert::Relative;
use super::options::{UnitValue, any_unit, check_increment, check_unit, seconds_precision, time_units};
use super::{ClassDef, Cx};
use crate::calendar::Calendar;
use crate::diff::{self, Rounding};
use crate::duration::{DateDur, Duration, Internal, add_days_to_time, add_time};
use crate::format::{self, Precision};
use crate::iso::{DateTime, IsoDate, Time};
use crate::num::{RoundingMode, round_to_increment};
use crate::units::{NS_PER_DAY, Unit};
use crate::{Error, R, Slot, Val};

fn this(cx: &mut Cx<'_>) -> R<Duration> {
    match cx.h.slot(cx.this) {
        Some(Slot::Duration(d)) => Ok(d),
        _ => Err(Error::type_("this is not a Temporal.Duration")),
    }
}

fn make(cx: &mut Cx<'_>, d: Duration) -> R<Val> {
    cx.h.create(Slot::Duration(d), None)
}

fn construct(cx: &mut Cx<'_>) -> R<Val> {
    let mut v = [0.0; 10];
    for (i, x) in v.iter_mut().enumerate() {
        let a = cx.arg(i);
        if !cx.is_undefined(a) {
            *x = cx.integral(a)?;
        }
    }
    let d = Duration::new(v)?;
    cx.h.create(Slot::Duration(d), cx.new_target)
}

fn from(cx: &mut Cx<'_>) -> R<Val> {
    let item = cx.arg(0);
    let d = cx.duration_arg(item)?;
    make(cx, d)
}

/// DateDurationDays: cuantos dias son unas unidades de calendario desde una fecha.
fn date_days(d: DateDur, date: IsoDate, cal: Calendar) -> R<i64> {
    let calendar_part = DateDur { days: 0, ..d };
    if calendar_part.sign() == 0 {
        return Ok(d.days);
    }
    let later = cal.date_add(date, calendar_part, false)?;
    Ok(d.days + (later.epoch_days() - date.epoch_days()))
}

fn compare(cx: &mut Cx<'_>) -> R<Val> {
    let (a, b, options) = (cx.arg(0), cx.arg(1), cx.arg(2));
    let one = cx.duration_arg(a)?;
    let two = cx.duration_arg(b)?;
    let o = cx.options(options)?;
    let relative = cx.relative_to(o)?;
    if one == two {
        return Ok(cx.h.number(0.0));
    }
    let (l1, l2) = (one.largest_unit(), two.largest_unit());
    let (mut x, mut y) = (one.internal(), two.internal());
    let (t1, t2) = match relative {
        Relative::Zoned(ns, ref tz, cal) if l1.is_date() || l2.is_date() => (diff::add_zoned(ns, tz, cal, x, false)?, diff::add_zoned(ns, tz, cal, y, false)?),
        _ => {
            if l1.is_calendar() || l2.is_calendar() {
                let Relative::Plain(date, cal) = relative else { return Err(Error::range("comparing calendar units needs relativeTo")) };
                x.date.days = date_days(x.date, date, cal)?;
                y.date.days = date_days(y.date, date, cal)?;
            }
            (add_days_to_time(x.time, x.date.days)?, add_days_to_time(y.time, y.date.days)?)
        }
    };
    Ok(cx.h.number(f64::from(t1.cmp(&t2) as i8)))
}

fn with(cx: &mut Cx<'_>) -> R<Val> {
    let d = this(cx)?;
    let like = cx.arg(0);
    let v = cx.partial_duration(like, d.0)?;
    let d = Duration::new(v)?;
    make(cx, d)
}

fn negated(cx: &mut Cx<'_>) -> R<Val> {
    let d = this(cx)?;
    make(cx, d.negated())
}

fn abs(cx: &mut Cx<'_>) -> R<Val> {
    let d = this(cx)?;
    make(cx, d.abs())
}

/// AddDurations.
fn plus(cx: &mut Cx<'_>, negate: bool) -> R<Val> {
    let d = this(cx)?;
    let other = cx.arg(0);
    let mut other = cx.duration_arg(other)?;
    if negate {
        other = other.negated();
    }
    let largest = d.largest_unit().larger(other.largest_unit());
    if largest.is_calendar() {
        return Err(Error::range("years, months and weeks cannot be added without relativeTo"));
    }
    let time = add_time(d.internal_24h()?.time, other.internal_24h()?.time)?;
    let out = Duration::from_internal(Internal { time, ..Internal::default() }, largest)?;
    make(cx, out)
}

fn add(cx: &mut Cx<'_>) -> R<Val> {
    plus(cx, false)
}

fn subtract(cx: &mut Cx<'_>) -> R<Val> {
    plus(cx, true)
}

/// El instante final de sumar la duracion a una fecha sin zona, y la fecha y hora de partida.
fn plain_span(d: &Duration, date: IsoDate, cal: Calendar) -> R<(DateTime, DateTime)> {
    let internal = d.internal_24h()?;
    let (days, time) = Time::from_nanos(internal.time);
    let date_dur = DateDur::new(internal.date.years, internal.date.months, internal.date.weeks, days)?;
    let target = cal.date_add(date, date_dur, false)?;
    Ok((DateTime::new(date, Time::default()), DateTime::new(target, time)))
}

fn round(cx: &mut Cx<'_>) -> R<Val> {
    let d = this(cx)?;
    let arg = cx.arg(0);
    let o = cx.short_options(arg, "smallestUnit")?;
    let largest = cx.unit_option(o, "largestUnit")?;
    let relative = cx.relative_to(o)?;
    let increment = cx.rounding_increment(o)?;
    let mode = cx.rounding_mode(o, RoundingMode::HalfExpand)?;
    let smallest = cx.unit_option(o, "smallestUnit")?;
    let largest = check_unit(largest, any_unit, true)?;
    let smallest = check_unit(smallest, any_unit, false)?;
    let smallest_given = smallest.is_some();
    let smallest = match smallest {
        Some(UnitValue::Unit(u)) => u,
        _ => Unit::Nanosecond,
    };
    let existing = d.largest_unit();
    let largest_given = largest.is_some();
    let largest = match largest {
        Some(UnitValue::Unit(u)) => u,
        _ => existing.larger(smallest),
    };
    if !smallest_given && !largest_given {
        return Err(Error::range("at least one of smallestUnit or largestUnit is required"));
    }
    if largest.larger(smallest) != largest {
        return Err(Error::range("largestUnit must be larger than smallestUnit"));
    }
    if let Some(max) = smallest.maximum_increment() {
        check_increment(increment, max, false)?;
    }
    if increment > 1 && largest != smallest && smallest.is_date() {
        return Err(Error::range("roundingIncrement needs largestUnit equal to smallestUnit for date units"));
    }
    let r = Rounding { largest, smallest, increment, mode };
    let out = match relative {
        Relative::Zoned(ns, tz, cal) => {
            let target = diff::add_zoned(ns, &tz, cal, d.internal(), false)?;
            let internal = diff::zoned_rounded(ns, target, &tz, cal, &r)?;
            let top = if largest.is_date() { Unit::Hour } else { largest };
            Duration::from_internal(internal, top)?
        }
        Relative::Plain(date, cal) => {
            let (start, end) = plain_span(&d, date, cal)?;
            let internal = diff::plain_rounded(start, end, cal, &r)?;
            Duration::from_internal(internal, largest)?
        }
        Relative::None => {
            if existing.is_calendar() || largest.is_calendar() {
                return Err(Error::range("years, months and weeks need relativeTo"));
            }
            let time = d.internal_24h()?.time;
            let internal = if smallest == Unit::Day {
                let days = round_to_increment(time, NS_PER_DAY * i128::from(increment), mode) / NS_PER_DAY;
                let date = DateDur::new(0, 0, 0, i64::try_from(days).map_err(|_| Error::range("duration is out of range"))?)?;
                Internal { date, time: 0 }
            } else {
                Internal { time: diff::round_time(time, increment, smallest, mode)?, ..Internal::default() }
            };
            Duration::from_internal(internal, largest)?
        }
    };
    make(cx, out)
}

fn total(cx: &mut Cx<'_>) -> R<Val> {
    let d = this(cx)?;
    let arg = cx.arg(0);
    let o = cx.short_options(arg, "unit")?;
    let relative = cx.relative_to(o)?;
    let unit = cx.unit_option(o, "unit")?;
    let Some(UnitValue::Unit(unit)) = unit else { return Err(Error::range("unit is required")) };
    let value = match relative {
        Relative::Zoned(ns, tz, cal) => {
            let target = diff::add_zoned(ns, &tz, cal, d.internal(), false)?;
            diff::zoned_total(ns, target, &tz, cal, unit)?
        }
        Relative::Plain(date, cal) => {
            let (start, end) = plain_span(&d, date, cal)?;
            diff::plain_total(start, end, cal, unit)?
        }
        Relative::None => {
            if d.largest_unit().is_calendar() || unit.is_calendar() {
                return Err(Error::range("years, months and weeks need relativeTo"));
            }
            diff::total_time(d.internal_24h()?.time, unit)
        }
    };
    Ok(cx.h.number(value))
}

fn to_string(cx: &mut Cx<'_>) -> R<Val> {
    let d = this(cx)?;
    let arg = cx.arg(0);
    let o = cx.options(arg)?;
    let digits = cx.fraction_digits(o)?;
    let mode = cx.rounding_mode(o, RoundingMode::Trunc)?;
    let smallest = cx.unit_option(o, "smallestUnit")?;
    let smallest = check_unit(smallest, time_units, false)?.and_then(|v| match v {
        UnitValue::Unit(u) => Some(u),
        UnitValue::Auto => None,
    });
    if matches!(smallest, Some(Unit::Hour | Unit::Minute)) {
        return Err(Error::range("smallestUnit cannot be hour or minute"));
    }
    let p = seconds_precision(smallest, digits);
    let mut d = d;
    if !(p.unit == Unit::Nanosecond && p.increment == 1) {
        let largest = d.largest_unit();
        let internal = d.internal();
        let time = diff::round_time(internal.time, p.increment, p.unit, mode)?;
        d = Duration::from_internal(Internal { date: internal.date, time }, largest.larger(Unit::Second))?;
    }
    let s = format::duration(&d, p.precision);
    Ok(cx.h.string(&s))
}

fn to_json(cx: &mut Cx<'_>) -> R<Val> {
    let d = this(cx)?;
    let s = format::duration(&d, Precision::Auto);
    Ok(cx.h.string(&s))
}

fn to_locale_string(cx: &mut Cx<'_>) -> R<Val> {
    this(cx)?;
    let (this, locales, options) = (cx.this, cx.arg(0), cx.arg(1));
    cx.h.locale_string(this, locales, options)
}

fn value_of(_: &mut Cx<'_>) -> R<Val> {
    Err(Error::type_("Do not use Temporal.Duration.prototype.valueOf; use Temporal.Duration.prototype.compare for comparison."))
}

fn field(cx: &mut Cx<'_>, i: usize) -> R<Val> {
    let d = this(cx)?;
    Ok(cx.h.number(d.0[i]))
}

fn sign(cx: &mut Cx<'_>) -> R<Val> {
    let d = this(cx)?;
    Ok(cx.h.number(f64::from(d.sign())))
}

fn blank(cx: &mut Cx<'_>) -> R<Val> {
    let d = this(cx)?;
    Ok(cx.h.boolean(d.sign() == 0))
}

pub const CLASS: ClassDef = ClassDef {
    name: "Duration",
    tag: "Temporal.Duration",
    constructor: Some(("Duration", 0, construct)),
    statics: &[("from", 1, from), ("compare", 2, compare)],
    methods: &[
        ("with", 1, with),
        ("negated", 0, negated),
        ("abs", 0, abs),
        ("add", 1, add),
        ("subtract", 1, subtract),
        ("round", 1, round),
        ("total", 1, total),
        ("toLocaleString", 0, to_locale_string),
        ("toString", 0, to_string),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
    ],
    getters: &[
        ("years", |cx| field(cx, 0)),
        ("months", |cx| field(cx, 1)),
        ("weeks", |cx| field(cx, 2)),
        ("days", |cx| field(cx, 3)),
        ("hours", |cx| field(cx, 4)),
        ("minutes", |cx| field(cx, 5)),
        ("seconds", |cx| field(cx, 6)),
        ("milliseconds", |cx| field(cx, 7)),
        ("microseconds", |cx| field(cx, 8)),
        ("nanoseconds", |cx| field(cx, 9)),
        ("sign", sign),
        ("blank", blank),
    ],
};
