//! `Temporal.ZonedDateTime` y `Temporal.Now`.

use super::convert::{DATE_FIELDS, OFFSET, OffsetBehaviour, TIME_FIELDS, Zoned};
use super::options::{OffsetOption, Options, UnitValue, check_increment, check_unit, date_units, seconds_precision, time_units};
use super::plain_date::{calendar_getter, make_duration};
use super::plain_time::{merge_time, round_time, time_getter};
use super::{ClassDef, Cx, Func};
use crate::calendar::{Calendar, FieldsFor};
use crate::diff;
use crate::duration::Internal;
use crate::format::{self, Precision, ShowCalendar};
use crate::iso::{DateTime, IsoDate, Time, check_instant};
use crate::num::{RoundingMode, round_as_if_positive, round_to_increment};
use crate::units::Unit;
use crate::zone::{Disambiguation, TimeZone};
use crate::{Error, R, Slot, Val};

type This = (i128, TimeZone, Calendar);

fn this(cx: &mut Cx<'_>) -> R<This> {
    match cx.h.slot(cx.this) {
        Some(Slot::Zoned(ns, tz, c)) => Ok((ns, tz, c)),
        _ => Err(Error::type_("this is not a Temporal.ZonedDateTime")),
    }
}

fn this_date(cx: &mut Cx<'_>) -> R<(IsoDate, Calendar)> {
    let (ns, tz, c) = this(cx)?;
    Ok((tz.local(ns)?.date, c))
}

fn this_time(cx: &mut Cx<'_>) -> R<Time> {
    let (ns, tz, _) = this(cx)?;
    Ok(tz.local(ns)?.time)
}

fn make(cx: &mut Cx<'_>, ns: i128, tz: TimeZone, cal: Calendar) -> R<Val> {
    cx.h.create(Slot::Zoned(check_instant(ns)?, tz, cal), None)
}

fn construct(cx: &mut Cx<'_>) -> R<Val> {
    let v = cx.arg(0);
    let ns = cx.h.to_bigint(v)?.ok_or_else(|| Error::range("instant is outside of supported range"))?;
    check_instant(ns)?;
    let zone = cx.arg(1);
    if cx.h.type_of(zone) != crate::Type::String {
        return Err(Error::type_("time zone must be a string"));
    }
    let s = cx.h.to_string(zone)?;
    let id = crate::parse::zone_identifier(&s).ok_or_else(|| Error::range("invalid time zone identifier"))?;
    let tz = cx.zone_of(id)?;
    let cal = cx.calendar_arg(2)?;
    cx.h.create(Slot::Zoned(ns, tz, cal), cx.new_target)
}

fn from(cx: &mut Cx<'_>) -> R<Val> {
    let (item, options) = (cx.arg(0), cx.arg(1));
    let (ns, tz, cal) = cx.zoned_arg(item, options)?;
    make(cx, ns, tz, cal)
}

fn compare(cx: &mut Cx<'_>) -> R<Val> {
    let (a, b) = (cx.arg(0), cx.arg(1));
    let none = cx.h.undefined();
    let a = cx.zoned_arg(a, none)?.0;
    let b = cx.zoned_arg(b, none)?.0;
    Ok(cx.h.number(f64::from(a.cmp(&b) as i8)))
}

fn with(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz, cal) = this(cx)?;
    let (like, options) = (cx.arg(0), cx.arg(1));
    cx.partial_object(like)?;
    let offset = tz.offset_nanos(ns);
    let dt = tz.local(ns)?;
    let fields = cal.fields(dt.date, FieldsFor::Date);
    let bag = cx.fields(like, cal, DATE_FIELDS | TIME_FIELDS | OFFSET, true, false)?;
    let fields = fields.merge(&bag.date);
    let t = dt.time;
    let merged = merge_time(t, bag.time);
    let o = cx.options(options)?;
    let how = cx.disambiguation(o)?;
    let option = cx.offset_option(o, OffsetOption::Prefer)?;
    let reject = cx.overflow(o)?;
    let date = cal.date_from_fields(&fields, reject)?;
    let time = Time::regulate(merged, reject)?;
    let z = Zoned { date, time: Some(time), behaviour: OffsetBehaviour::Option, offset: bag.offset.unwrap_or(offset), match_minutes: false };
    let out = cx.interpret(&z, &tz, how, option)?;
    make(cx, out, tz, cal)
}

fn with_time(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz, cal) = this(cx)?;
    let date = tz.local(ns)?.date;
    let arg = cx.arg(0);
    let out = if cx.is_undefined(arg) {
        tz.start_of_day(date)?
    } else {
        let none = cx.h.undefined();
        let time = cx.time_arg(arg, none)?;
        tz.epoch_nanos(DateTime::new(date, time), Disambiguation::Compatible)?
    };
    make(cx, out, tz, cal)
}

fn with_zone(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, _, cal) = this(cx)?;
    let v = cx.arg(0);
    let tz = cx.zone_from(v)?;
    make(cx, ns, tz, cal)
}

fn with_calendar(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz, _) = this(cx)?;
    let v = cx.arg(0);
    let cal = cx.calendar_from(v)?;
    make(cx, ns, tz, cal)
}

fn shift(cx: &mut Cx<'_>, negate: bool) -> R<Val> {
    let (ns, tz, cal) = this(cx)?;
    let (arg, options) = (cx.arg(0), cx.arg(1));
    let mut d = cx.duration_arg(arg)?;
    if negate {
        d = d.negated();
    }
    let o = cx.options(options)?;
    let reject = cx.overflow(o)?;
    let out = diff::add_zoned(ns, &tz, cal, d.internal(), reject)?;
    make(cx, out, tz, cal)
}

fn add(cx: &mut Cx<'_>) -> R<Val> {
    shift(cx, false)
}

fn subtract(cx: &mut Cx<'_>) -> R<Val> {
    shift(cx, true)
}

fn difference(cx: &mut Cx<'_>, since: bool) -> R<Val> {
    let (ns, tz, cal) = this(cx)?;
    let (other, options) = (cx.arg(0), cx.arg(1));
    let none = cx.h.undefined();
    let (other, other_tz, other_cal) = cx.zoned_arg(other, none)?;
    if cal != other_cal {
        return Err(Error::range("cannot compute a difference between dates of different calendars"));
    }
    let any: fn(Unit) -> bool = |u| date_units(u) || time_units(u);
    let r = cx.difference_settings(options, since, any, Unit::Nanosecond, Unit::Hour)?;
    if !r.largest.is_date() {
        let internal = diff::instants(ns, other, &r)?;
        return make_duration(cx, internal, r.largest, since);
    }
    if !tz.equals(&other_tz) {
        return Err(Error::range("calendar units need the same time zone"));
    }
    let mut internal = Internal::default();
    if ns != other {
        internal = diff::zoned_rounded(ns, other, &tz, cal, &r)?;
    }
    make_duration(cx, internal, Unit::Hour, since)
}

fn until(cx: &mut Cx<'_>) -> R<Val> {
    difference(cx, false)
}

fn since(cx: &mut Cx<'_>) -> R<Val> {
    difference(cx, true)
}

fn round(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz, cal) = this(cx)?;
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
    if unit == Unit::Nanosecond && increment == 1 {
        return make(cx, ns, tz, cal);
    }
    let dt = tz.local(ns)?;
    let out = if unit == Unit::Day {
        let start = tz.start_of_day(dt.date)?;
        let end = tz.start_of_day(dt.date.add_days(1)?)?;
        let length = end - start;
        if length <= 0 || ns < start {
            return Err(Error::range("cannot round in this time zone"));
        }
        start + round_to_increment(ns - start, length, mode)
    } else {
        let (days, time) = round_time(dt.time, increment, unit, mode);
        let z =
            Zoned { date: dt.date.add_days(days)?, time: Some(time), behaviour: OffsetBehaviour::Option, offset: tz.offset_nanos(ns), match_minutes: false };
        cx.interpret(&z, &tz, Disambiguation::Compatible, OffsetOption::Prefer)?
    };
    make(cx, out, tz, cal)
}

fn equals(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz, cal) = this(cx)?;
    let other = cx.arg(0);
    let none = cx.h.undefined();
    let (other, other_tz, other_cal) = cx.zoned_arg(other, none)?;
    Ok(cx.h.boolean(ns == other && tz.equals(&other_tz) && cal == other_cal))
}

/// Como se escribe una fecha de zona.
struct Show {
    precision: Precision,
    calendar: ShowCalendar,
    /// `None`: sin zona. `Some(critica)`.
    zone: Option<bool>,
    offset: bool,
}

fn text(ns: i128, tz: &TimeZone, cal: Calendar, show: &Show) -> R<String> {
    let mut s = format::date_time(tz.local(ns)?, show.precision);
    if show.offset {
        s.push_str(&format::offset_rounded(tz.offset_nanos(ns)));
    }
    if let Some(critical) = show.zone {
        s.push('[');
        if critical {
            s.push('!');
        }
        s.push_str(&tz.id());
        s.push(']');
    }
    s.push_str(&format::calendar(cal, show.calendar));
    Ok(s)
}

const PLAIN: Show = Show { precision: Precision::Auto, calendar: ShowCalendar::Auto, zone: Some(false), offset: true };

fn to_string(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz, cal) = this(cx)?;
    let arg = cx.arg(0);
    let o: Options = cx.options(arg)?;
    let calendar = cx.show_calendar(o)?;
    let digits = cx.fraction_digits(o)?;
    let offset = cx.option_enum(o, "offset", &[("auto", true), ("never", false)])?.unwrap_or(true);
    let mode = cx.rounding_mode(o, RoundingMode::Trunc)?;
    let smallest = cx.unit_option(o, "smallestUnit")?;
    let zone = cx.option_enum(o, "timeZoneName", &[("auto", Some(false)), ("never", None), ("critical", Some(true))])?.unwrap_or(Some(false));
    let smallest = match smallest {
        Some(UnitValue::Unit(u)) if !u.is_date() && u != Unit::Hour => Some(u),
        None => None,
        _ => return Err(Error::range("invalid smallestUnit")),
    };
    let p = seconds_precision(smallest, digits);
    let rounded = round_as_if_positive(ns, p.unit.nanos() * i128::from(p.increment), mode);
    let s = text(rounded, &tz, cal, &Show { precision: p.precision, calendar, zone, offset })?;
    Ok(cx.h.string(&s))
}

fn to_json(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz, cal) = this(cx)?;
    let s = text(ns, &tz, cal, &PLAIN)?;
    Ok(cx.h.string(&s))
}

fn to_locale_string(cx: &mut Cx<'_>) -> R<Val> {
    this(cx)?;
    let (this, locales, options) = (cx.this, cx.arg(0), cx.arg(1));
    cx.h.locale_string(this, locales, options)
}

fn value_of(_: &mut Cx<'_>) -> R<Val> {
    Err(Error::type_("Do not use Temporal.ZonedDateTime.prototype.valueOf; use Temporal.ZonedDateTime.prototype.compare for comparison."))
}

fn start_of_day(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz, cal) = this(cx)?;
    let out = tz.start_of_day(tz.local(ns)?.date)?;
    make(cx, out, tz, cal)
}

fn transition(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz, cal) = this(cx)?;
    let arg = cx.arg(0);
    let o = cx.short_options(arg, "direction")?;
    let Some(next) = cx.option_enum(o, "direction", &[("next", true), ("previous", false)])? else {
        return Err(Error::range("direction is required"));
    };
    let found = if next { tz.next_transition(ns) } else { tz.previous_transition(ns) };
    match found {
        Some(t) => make(cx, t, tz, cal),
        None => Ok(cx.h.null()),
    }
}

fn to_instant(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, ..) = this(cx)?;
    cx.h.create(Slot::Instant(ns), None)
}

fn to_date(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this_date(cx)?;
    cx.h.create(Slot::Date(date, cal), None)
}

fn to_time(cx: &mut Cx<'_>) -> R<Val> {
    let t = this_time(cx)?;
    cx.h.create(Slot::Time(t), None)
}

fn to_date_time(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz, cal) = this(cx)?;
    let dt = tz.local(ns)?;
    cx.h.create(Slot::DateTime(dt, cal), None)
}

fn time_zone_id(cx: &mut Cx<'_>) -> R<Val> {
    let (_, tz, _) = this(cx)?;
    Ok(cx.h.string(&tz.id()))
}

fn epoch_milliseconds(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, ..) = this(cx)?;
    Ok(cx.h.number(ns.div_euclid(1_000_000) as f64))
}

fn epoch_nanoseconds(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, ..) = this(cx)?;
    cx.h.bigint(ns)
}

fn offset_nanoseconds(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz, _) = this(cx)?;
    Ok(cx.h.number(tz.offset_nanos(ns) as f64))
}

fn offset(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz, _) = this(cx)?;
    Ok(cx.h.string(&format::offset_exact(tz.offset_nanos(ns))))
}

fn hours_in_day(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz, _) = this(cx)?;
    let today = tz.local(ns)?.date;
    let start = tz.start_of_day(today)?;
    let end = tz.start_of_day(today.add_days(1)?)?;
    Ok(cx.h.number(diff::total_time(end - start, Unit::Hour)))
}

const GETTERS: &[(&str, Func)] = &[
    ("timeZoneId", time_zone_id),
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
    ("epochMilliseconds", epoch_milliseconds),
    ("epochNanoseconds", epoch_nanoseconds),
    calendar_getter!("dayOfWeek", this_date, DayOfWeek),
    calendar_getter!("dayOfYear", this_date, DayOfYear),
    calendar_getter!("weekOfYear", this_date, WeekOfYear),
    calendar_getter!("yearOfWeek", this_date, YearOfWeek),
    ("hoursInDay", hours_in_day),
    calendar_getter!("daysInWeek", this_date, DaysInWeek),
    calendar_getter!("daysInMonth", this_date, DaysInMonth),
    calendar_getter!("daysInYear", this_date, DaysInYear),
    calendar_getter!("monthsInYear", this_date, MonthsInYear),
    calendar_getter!("inLeapYear", this_date, InLeapYear),
    ("offsetNanoseconds", offset_nanoseconds),
    ("offset", offset),
];

pub const CLASS: ClassDef = ClassDef {
    name: "ZonedDateTime",
    tag: "Temporal.ZonedDateTime",
    constructor: Some(("ZonedDateTime", 2, construct)),
    statics: &[("from", 1, from), ("compare", 2, compare)],
    methods: &[
        ("with", 1, with),
        ("withCalendar", 1, with_calendar),
        ("withPlainTime", 0, with_time),
        ("withTimeZone", 1, with_zone),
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
        ("startOfDay", 0, start_of_day),
        ("getTimeZoneTransition", 1, transition),
        ("toInstant", 0, to_instant),
        ("toPlainDate", 0, to_date),
        ("toPlainTime", 0, to_time),
        ("toPlainDateTime", 0, to_date_time),
    ],
    getters: GETTERS,
};

// ---- Temporal.Now ----

/// SystemUTCEpochNanoseconds, con la resolucion de `Date.now`.
fn now(cx: &mut Cx<'_>) -> i128 {
    i128::from(cx.h.now_ms()) * 1_000_000
}

/// El instante de ahora y la zona del argumento (la del usuario si no se da).
fn now_in(cx: &mut Cx<'_>) -> R<(i128, TimeZone)> {
    let v = cx.arg(0);
    let tz = if cx.is_undefined(v) { TimeZone::Named(cx.h.system_zone()) } else { cx.zone_from(v)? };
    Ok((now(cx), tz))
}

fn now_zone_id(cx: &mut Cx<'_>) -> R<Val> {
    let id = cx.h.system_zone().id;
    Ok(cx.h.string(&id))
}

fn now_instant(cx: &mut Cx<'_>) -> R<Val> {
    let ns = now(cx);
    cx.h.create(Slot::Instant(ns), None)
}

fn now_date_time(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz) = now_in(cx)?;
    let dt = tz.local(ns)?;
    cx.h.create(Slot::DateTime(dt, Calendar::Iso), None)
}

fn now_zoned(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz) = now_in(cx)?;
    make(cx, ns, tz, Calendar::Iso)
}

fn now_date(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz) = now_in(cx)?;
    let dt = tz.local(ns)?;
    cx.h.create(Slot::Date(dt.date, Calendar::Iso), None)
}

fn now_time(cx: &mut Cx<'_>) -> R<Val> {
    let (ns, tz) = now_in(cx)?;
    let dt = tz.local(ns)?;
    cx.h.create(Slot::Time(dt.time), None)
}

pub const NOW: ClassDef = ClassDef {
    name: "Now",
    tag: "Temporal.Now",
    constructor: None,
    statics: &[
        ("instant", 0, now_instant),
        ("timeZoneId", 0, now_zone_id),
        ("plainDateTimeISO", 0, now_date_time),
        ("zonedDateTimeISO", 0, now_zoned),
        ("plainDateISO", 0, now_date),
        ("plainTimeISO", 0, now_time),
    ],
    methods: &[],
    getters: &[],
};
