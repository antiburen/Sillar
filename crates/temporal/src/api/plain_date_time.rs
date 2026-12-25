//! `Temporal.PlainDateTime`.

use super::convert::{DATE_FIELDS, TIME_FIELDS};
use super::options::{Options, UnitValue, check_increment, check_unit, date_units, seconds_precision, time_units};
use super::plain_date::{calendar_getter, constructor_date, make_duration};
use super::plain_time::{constructor_time, merge_time, round_time, time_getter};
use super::{ClassDef, Cx, Func};
use crate::calendar::{Calendar, FieldsFor};
use crate::diff;
use crate::duration::{DateDur, Internal};
use crate::format::{self, Precision, ShowCalendar};
use crate::iso::{DateTime, IsoDate, Time};
use crate::num::RoundingMode;
use crate::units::Unit;
use crate::{Error, R, Slot, Val};

fn this(cx: &mut Cx<'_>) -> R<(DateTime, Calendar)> {
    match cx.h.slot(cx.this) {
        Some(Slot::DateTime(d, c)) => Ok((d, c)),
        _ => Err(Error::type_("this is not a Temporal.PlainDateTime")),
    }
}

fn this_date(cx: &mut Cx<'_>) -> R<(IsoDate, Calendar)> {
    this(cx).map(|(d, c)| (d.date, c))
}

fn this_time(cx: &mut Cx<'_>) -> R<Time> {
    this(cx).map(|(d, _)| d.time)
}

pub fn make(cx: &mut Cx<'_>, dt: DateTime, cal: Calendar) -> R<Val> {
    cx.h.create(Slot::DateTime(dt.check_limits()?, cal), None)
}

fn construct(cx: &mut Cx<'_>) -> R<Val> {
    let (y, m, d) = (cx.arg(0), cx.arg(1), cx.arg(2));
    let y = cx.integer(y)?;
    let m = cx.integer(m)?;
    let d = cx.integer(d)?;
    let time = constructor_time(cx, 3)?;
    let cal = cx.calendar_arg(9)?;
    let date = constructor_date(y, m, d)?;
    let dt = DateTime::new(date, Time::regulate(time, true)?).check_limits()?;
    cx.h.create(Slot::DateTime(dt, cal), cx.new_target)
}

fn from(cx: &mut Cx<'_>) -> R<Val> {
    let (item, options) = (cx.arg(0), cx.arg(1));
    let (dt, cal) = cx.date_time_arg(item, options)?;
    make(cx, dt, cal)
}

fn compare(cx: &mut Cx<'_>) -> R<Val> {
    let (a, b) = (cx.arg(0), cx.arg(1));
    let none = cx.h.undefined();
    let a = cx.date_time_arg(a, none)?.0;
    let b = cx.date_time_arg(b, none)?.0;
    Ok(cx.h.number(f64::from(a.cmp(&b) as i8)))
}

fn with(cx: &mut Cx<'_>) -> R<Val> {
    let (dt, cal) = this(cx)?;
    let (like, options) = (cx.arg(0), cx.arg(1));
    cx.partial_object(like)?;
    let fields = cal.fields(dt.date, FieldsFor::Date);
    let bag = cx.fields(like, cal, DATE_FIELDS | TIME_FIELDS, true, false)?;
    let fields = fields.merge(&bag.date);
    let t = dt.time;
    let merged = merge_time(t, bag.time);
    let o = cx.options(options)?;
    let reject = cx.overflow(o)?;
    let date = cal.date_from_fields(&fields, reject)?;
    let time = Time::regulate(merged, reject)?;
    make(cx, DateTime::new(date, time), cal)
}

fn with_time(cx: &mut Cx<'_>) -> R<Val> {
    let (dt, cal) = this(cx)?;
    let arg = cx.arg(0);
    let time = if cx.is_undefined(arg) {
        Time::default()
    } else {
        let none = cx.h.undefined();
        cx.time_arg(arg, none)?
    };
    make(cx, DateTime::new(dt.date, time), cal)
}

fn with_calendar(cx: &mut Cx<'_>) -> R<Val> {
    let (dt, _) = this(cx)?;
    let v = cx.arg(0);
    let cal = cx.calendar_from(v)?;
    make(cx, dt, cal)
}

fn shift(cx: &mut Cx<'_>, negate: bool) -> R<Val> {
    let (dt, cal) = this(cx)?;
    let (arg, options) = (cx.arg(0), cx.arg(1));
    let mut d = cx.duration_arg(arg)?;
    if negate {
        d = d.negated();
    }
    let o = cx.options(options)?;
    let reject = cx.overflow(o)?;
    let internal = d.internal_24h()?;
    let (days, time) = Time::from_nanos(dt.time.nanos() + internal.time);
    let date_dur = DateDur::new(internal.date.years, internal.date.months, internal.date.weeks, days)?;
    let date = cal.date_add(dt.date, date_dur, reject)?;
    make(cx, DateTime::new(date, time), cal)
}

fn add(cx: &mut Cx<'_>) -> R<Val> {
    shift(cx, false)
}

fn subtract(cx: &mut Cx<'_>) -> R<Val> {
    shift(cx, true)
}

fn difference(cx: &mut Cx<'_>, since: bool) -> R<Val> {
    let (dt, cal) = this(cx)?;
    let (other, options) = (cx.arg(0), cx.arg(1));
    let none = cx.h.undefined();
    let (other, other_cal) = cx.date_time_arg(other, none)?;
    if cal != other_cal {
        return Err(Error::range("cannot compute a difference between dates of different calendars"));
    }
    let any: fn(Unit) -> bool = |u| date_units(u) || time_units(u);
    let r = cx.difference_settings(options, since, any, Unit::Nanosecond, Unit::Day)?;
    let mut internal = Internal::default();
    if dt != other {
        internal = diff::plain_rounded(dt, other, cal, &r)?;
    }
    make_duration(cx, internal, r.largest, since)
}

fn until(cx: &mut Cx<'_>) -> R<Val> {
    difference(cx, false)
}

fn since(cx: &mut Cx<'_>) -> R<Val> {
    difference(cx, true)
}

fn round(cx: &mut Cx<'_>) -> R<Val> {
    let (dt, cal) = this(cx)?;
    let arg = cx.arg(0);
    let o = cx.short_options(arg, "smallestUnit")?;
    let increment = cx.rounding_increment(o)?;
    let mode = cx.rounding_mode(o, RoundingMode::HalfExpand)?;
    let smallest = cx.unit_option(o, "smallestUnit")?;
    let allowed: fn(Unit) -> bool = |u| u >= Unit::Day;
    let Some(UnitValue::Unit(unit)) = check_unit(smallest, allowed, false)? else {
        return Err(Error::range("smallestUnit is required"));
    };
    match unit.maximum_increment() {
        None => check_increment(increment, 1, true)?,
        Some(max) => check_increment(increment, max, false)?,
    }
    let (days, time) = round_time(dt.time, increment, unit, mode);
    let date = dt.date.add_days(days)?;
    make(cx, DateTime::new(date, time), cal)
}

fn equals(cx: &mut Cx<'_>) -> R<Val> {
    let (dt, cal) = this(cx)?;
    let other = cx.arg(0);
    let none = cx.h.undefined();
    let other = cx.date_time_arg(other, none)?;
    Ok(cx.h.boolean(other == (dt, cal)))
}

fn text(dt: DateTime, cal: Calendar, precision: Precision, show: ShowCalendar) -> String {
    format::date_time(dt, precision) + &format::calendar(cal, show)
}

fn to_string(cx: &mut Cx<'_>) -> R<Val> {
    let (dt, cal) = this(cx)?;
    let arg = cx.arg(0);
    let o: Options = cx.options(arg)?;
    let show = cx.show_calendar(o)?;
    let digits = cx.fraction_digits(o)?;
    let mode = cx.rounding_mode(o, RoundingMode::Trunc)?;
    let smallest = cx.unit_option(o, "smallestUnit")?;
    let smallest = match smallest {
        Some(UnitValue::Unit(u)) if !u.is_date() && u != Unit::Hour => Some(u),
        None => None,
        _ => return Err(Error::range("invalid smallestUnit")),
    };
    let p = seconds_precision(smallest, digits);
    let (days, time) = round_time(dt.time, p.increment, p.unit, mode);
    let rounded = DateTime::new(dt.date.add_days(days)?, time).check_limits()?;
    Ok(cx.h.string(&text(rounded, cal, p.precision, show)))
}

fn to_json(cx: &mut Cx<'_>) -> R<Val> {
    let (dt, cal) = this(cx)?;
    Ok(cx.h.string(&text(dt, cal, Precision::Auto, ShowCalendar::Auto)))
}

fn to_locale_string(cx: &mut Cx<'_>) -> R<Val> {
    this(cx)?;
    let (this, locales, options) = (cx.this, cx.arg(0), cx.arg(1));
    cx.h.locale_string(this, locales, options)
}

fn value_of(_: &mut Cx<'_>) -> R<Val> {
    Err(Error::type_("Do not use Temporal.PlainDateTime.prototype.valueOf; use Temporal.PlainDateTime.prototype.compare for comparison."))
}

fn to_zoned(cx: &mut Cx<'_>) -> R<Val> {
    let (dt, cal) = this(cx)?;
    let (zone, options) = (cx.arg(0), cx.arg(1));
    let tz = cx.zone_from(zone)?;
    let o = cx.options(options)?;
    let how = cx.disambiguation(o)?;
    let ns = tz.epoch_nanos(dt, how)?;
    cx.h.create(Slot::Zoned(ns, tz, cal), None)
}

fn to_date(cx: &mut Cx<'_>) -> R<Val> {
    let (dt, cal) = this(cx)?;
    cx.h.create(Slot::Date(dt.date, cal), None)
}

fn to_time(cx: &mut Cx<'_>) -> R<Val> {
    let (dt, _) = this(cx)?;
    cx.h.create(Slot::Time(dt.time), None)
}

const GETTERS: &[(&str, Func)] = &[
    calendar_getter!("calendarId", this_date, CalendarId),
    calendar_getter!("era", this_date, Era),
    calendar_getter!("eraYear", this_date, EraYear),
    calendar_getter!("year", this_date, Year),
    calendar_getter!("month", this_date, Month),
    calendar_getter!("monthCode", this_date, MonthCode),
    calendar_getter!("day", this_date, Day),
    time_getter!("hour", this_time, hour),
    time_getter!("minute", this_time, minute),
    time_getter!("second", this_time, second),
    time_getter!("millisecond", this_time, ms),
    time_getter!("microsecond", this_time, us),
    time_getter!("nanosecond", this_time, ns),
    calendar_getter!("dayOfWeek", this_date, DayOfWeek),
    calendar_getter!("dayOfYear", this_date, DayOfYear),
    calendar_getter!("weekOfYear", this_date, WeekOfYear),
    calendar_getter!("yearOfWeek", this_date, YearOfWeek),
    calendar_getter!("daysInWeek", this_date, DaysInWeek),
    calendar_getter!("daysInMonth", this_date, DaysInMonth),
    calendar_getter!("daysInYear", this_date, DaysInYear),
    calendar_getter!("monthsInYear", this_date, MonthsInYear),
    calendar_getter!("inLeapYear", this_date, InLeapYear),
];

pub const CLASS: ClassDef = ClassDef {
    name: "PlainDateTime",
    tag: "Temporal.PlainDateTime",
    constructor: Some(("PlainDateTime", 3, construct)),
    statics: &[("from", 1, from), ("compare", 2, compare)],
    methods: &[
        ("with", 1, with),
        ("withCalendar", 1, with_calendar),
        ("withPlainTime", 0, with_time),
        ("add", 1, add),
        ("subtract", 1, subtract),
        ("until", 1, until),
        ("since", 1, since),
        ("round", 1, round),
        ("equals", 1, equals),
        ("toLocaleString", 0, to_locale_string),
        ("toJSON", 0, to_json),
        ("toString", 0, to_string),
        ("valueOf", 0, value_of),
        ("toZonedDateTime", 1, to_zoned),
        ("toPlainDate", 0, to_date),
        ("toPlainTime", 0, to_time),
    ],
    getters: GETTERS,
};
