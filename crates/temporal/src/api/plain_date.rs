//! `Temporal.PlainDate`, y los accesores de calendario que comparten las demas fechas.

use super::convert::{DATE_FIELDS, DAY, MONTH, MONTH_CODE, YEAR};
use super::options::{Options, date_units};
use super::{ClassDef, Cx, Func};
use crate::calendar::{Calendar, FieldsFor, month_code_string};
use crate::diff;
use crate::duration::{Duration, Internal};
use crate::format::{self, ShowCalendar};
use crate::iso::{DateTime, IsoDate, Time};
use crate::units::Unit;
use crate::zone::{Disambiguation, TimeZone};
use crate::{Error, R, Slot, Type, Val};

fn this(cx: &mut Cx<'_>) -> R<(IsoDate, Calendar)> {
    match cx.h.slot(cx.this) {
        Some(Slot::Date(d, c)) => Ok((d, c)),
        _ => Err(Error::type_("this is not a Temporal.PlainDate")),
    }
}

/// CreateTemporalDate.
pub fn make(cx: &mut Cx<'_>, date: IsoDate, cal: Calendar) -> R<Val> {
    cx.h.create(Slot::Date(date.check_limits()?, cal), None)
}

pub fn make_duration(cx: &mut Cx<'_>, internal: Internal, largest: Unit, negate: bool) -> R<Val> {
    let d = Duration::from_internal(internal, largest)?;
    let d = if negate { d.negated() } else { d };
    cx.h.create(Slot::Duration(d), None)
}

/// El accesor de calendario numero `which` (el orden de [`date_getters`]) de una fecha.
pub fn calendar_field(cx: &mut Cx<'_>, date: IsoDate, cal: Calendar, which: CalendarGetter) -> R<Val> {
    use CalendarGetter::*;
    let iso = cal == Calendar::Iso;
    let number = |cx: &mut Cx<'_>, n: i64| Ok(cx.h.number(n as f64));
    match which {
        CalendarId => Ok(cx.h.string(cal.id())),
        DayOfWeek => number(cx, date.day_of_week().into()),
        DaysInWeek => number(cx, 7),
        WeekOfYear | YearOfWeek if !iso => Ok(cx.h.undefined()),
        WeekOfYear => number(cx, date.week_of_year().0.into()),
        YearOfWeek => number(cx, date.week_of_year().1.into()),
        _ => {
            let d = cal.date(date);
            match which {
                Era => Ok(match d.era {
                    Some(e) => cx.h.string(e.0),
                    None => cx.h.undefined(),
                }),
                EraYear => match d.era {
                    Some(e) => number(cx, e.1),
                    None => Ok(cx.h.undefined()),
                },
                Year => number(cx, d.year),
                Month => number(cx, d.month.into()),
                MonthCode => Ok(cx.h.string(&month_code_string(d.month_code))),
                Day => number(cx, d.day.into()),
                DayOfYear => number(cx, d.day_of_year),
                DaysInMonth => number(cx, d.days_in_month.into()),
                DaysInYear => number(cx, d.days_in_year),
                MonthsInYear => number(cx, d.months_in_year.into()),
                _ => Ok(cx.h.boolean(d.in_leap_year)),
            }
        }
    }
}

#[derive(Clone, Copy)]
pub enum CalendarGetter {
    CalendarId,
    Era,
    EraYear,
    Year,
    Month,
    MonthCode,
    Day,
    DayOfWeek,
    DayOfYear,
    WeekOfYear,
    YearOfWeek,
    DaysInWeek,
    DaysInMonth,
    DaysInYear,
    MonthsInYear,
    InLeapYear,
}

/// El accesor de calendario `$which` de la fecha que da `$this`.
macro_rules! calendar_getter {
    ($name:literal, $this:path, $which:ident) => {
        ($name, {
            fn get(cx: &mut $crate::api::Cx<'_>) -> $crate::R<$crate::Val> {
                let (date, cal) = $this(cx)?;
                $crate::api::plain_date::calendar_field(cx, date, cal, $crate::api::plain_date::CalendarGetter::$which)
            }
            get as $crate::api::Func
        })
    };
}
pub(super) use calendar_getter;

const GETTERS: &[(&str, Func)] = &[
    calendar_getter!("era", this, Era),
    calendar_getter!("eraYear", this, EraYear),
    calendar_getter!("calendarId", this, CalendarId),
    calendar_getter!("year", this, Year),
    calendar_getter!("month", this, Month),
    calendar_getter!("monthCode", this, MonthCode),
    calendar_getter!("day", this, Day),
    calendar_getter!("dayOfWeek", this, DayOfWeek),
    calendar_getter!("dayOfYear", this, DayOfYear),
    calendar_getter!("weekOfYear", this, WeekOfYear),
    calendar_getter!("yearOfWeek", this, YearOfWeek),
    calendar_getter!("daysInWeek", this, DaysInWeek),
    calendar_getter!("daysInMonth", this, DaysInMonth),
    calendar_getter!("daysInYear", this, DaysInYear),
    calendar_getter!("monthsInYear", this, MonthsInYear),
    calendar_getter!("inLeapYear", this, InLeapYear),
];

fn construct(cx: &mut Cx<'_>) -> R<Val> {
    let (y, m, d) = (cx.arg(0), cx.arg(1), cx.arg(2));
    let y = cx.integer(y)?;
    let m = cx.integer(m)?;
    let d = cx.integer(d)?;
    let cal = cx.calendar_arg(3)?;
    let date = constructor_date(y, m, d)?.check_limits()?;
    cx.h.create(Slot::Date(date, cal), cx.new_target)
}

/// La fecha ISO de los argumentos de un constructor.
pub fn constructor_date(y: f64, m: f64, d: f64) -> R<IsoDate> {
    let int = |v: f64| v.clamp(-1e12, 1e12) as i64;
    let (y, m, d) = (int(y), int(m), int(d));
    if !IsoDate::is_valid(y, m, d) {
        return Err(Error::range("invalid ISO date"));
    }
    IsoDate::new(y, m as u8, d as u8)
}

fn from(cx: &mut Cx<'_>) -> R<Val> {
    let (item, options) = (cx.arg(0), cx.arg(1));
    let (date, cal) = cx.date_arg(item, options)?;
    make(cx, date, cal)
}

fn compare(cx: &mut Cx<'_>) -> R<Val> {
    let (a, b) = (cx.arg(0), cx.arg(1));
    let none = cx.h.undefined();
    let a = cx.date_arg(a, none)?.0;
    let b = cx.date_arg(b, none)?.0;
    Ok(cx.h.number(f64::from(a.cmp(&b) as i8)))
}

fn to_year_month(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    let fields = cal.fields(date, FieldsFor::YearMonth);
    let out = cal.year_month_from_fields(&fields, false)?;
    cx.h.create(Slot::YearMonth(out, cal), None)
}

fn to_month_day(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    let fields = cal.fields(date, FieldsFor::MonthDay);
    let out = cal.month_day_from_fields(&fields, false)?;
    cx.h.create(Slot::MonthDay(out, cal), None)
}

fn shift(cx: &mut Cx<'_>, negate: bool) -> R<Val> {
    let (date, cal) = this(cx)?;
    let (arg, options) = (cx.arg(0), cx.arg(1));
    let mut d = cx.duration_arg(arg)?;
    if negate {
        d = d.negated();
    }
    let date_dur = d.date_without_time()?;
    let o = cx.options(options)?;
    let reject = cx.overflow(o)?;
    let out = cal.date_add(date, date_dur, reject)?;
    make(cx, out, cal)
}

fn add(cx: &mut Cx<'_>) -> R<Val> {
    shift(cx, false)
}

fn subtract(cx: &mut Cx<'_>) -> R<Val> {
    shift(cx, true)
}

fn with(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    let (like, options) = (cx.arg(0), cx.arg(1));
    cx.partial_object(like)?;
    let fields = cal.fields(date, FieldsFor::Date);
    let bag = cx.fields(like, cal, DATE_FIELDS, true, false)?;
    let fields = fields.merge(&bag.date);
    let o = cx.options(options)?;
    let reject = cx.overflow(o)?;
    let out = cal.date_from_fields(&fields, reject)?;
    make(cx, out, cal)
}

fn with_calendar(cx: &mut Cx<'_>) -> R<Val> {
    let (date, _) = this(cx)?;
    let v = cx.arg(0);
    let cal = cx.calendar_from(v)?;
    make(cx, date, cal)
}

fn difference(cx: &mut Cx<'_>, since: bool) -> R<Val> {
    let (date, cal) = this(cx)?;
    let (other, options) = (cx.arg(0), cx.arg(1));
    let none = cx.h.undefined();
    let (other, other_cal) = cx.date_arg(other, none)?;
    if cal != other_cal {
        return Err(Error::range("cannot compute a difference between dates of different calendars"));
    }
    let r = cx.difference_settings(options, since, date_units, Unit::Day, Unit::Day)?;
    let mut internal = Internal::default();
    if date != other {
        let diff = cal.date_until(date, other, r.largest)?;
        internal = diff::dates_rounded(diff, date, other, cal, &r)?;
    }
    make_duration(cx, internal, Unit::Day, since)
}

fn until(cx: &mut Cx<'_>) -> R<Val> {
    difference(cx, false)
}

fn since(cx: &mut Cx<'_>) -> R<Val> {
    difference(cx, true)
}

fn equals(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    let other = cx.arg(0);
    let none = cx.h.undefined();
    let other = cx.date_arg(other, none)?;
    Ok(cx.h.boolean(other == (date, cal)))
}

fn to_date_time(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    let arg = cx.arg(0);
    let time = if cx.is_undefined(arg) {
        Time::default()
    } else {
        let none = cx.h.undefined();
        cx.time_arg(arg, none)?
    };
    let dt = DateTime::new(date, time).check_limits()?;
    cx.h.create(Slot::DateTime(dt, cal), None)
}

fn to_zoned(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    let item = cx.arg(0);
    let (tz, time): (TimeZone, Val) = if cx.h.type_of(item) == Type::Object {
        let like = cx.h.get(item, "timeZone")?;
        if cx.is_undefined(like) {
            (cx.zone_from(item)?, like)
        } else {
            let tz = cx.zone_from(like)?;
            (tz, cx.h.get(item, "plainTime")?)
        }
    } else {
        (cx.zone_from(item)?, cx.h.undefined())
    };
    let ns = if cx.is_undefined(time) {
        tz.start_of_day(date)?
    } else {
        let none = cx.h.undefined();
        let time = cx.time_arg(time, none)?;
        let dt = DateTime::new(date, time).check_limits()?;
        tz.epoch_nanos(dt, Disambiguation::Compatible)?
    };
    cx.h.create(Slot::Zoned(ns, tz, cal), None)
}

/// El texto de una fecha con su anotacion de calendario.
pub fn to_text(date: IsoDate, cal: Calendar, show: ShowCalendar) -> String {
    format::date(date) + &format::calendar(cal, show)
}

fn to_string(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    let arg = cx.arg(0);
    let o: Options = cx.options(arg)?;
    let show = cx.show_calendar(o)?;
    Ok(cx.h.string(&to_text(date, cal, show)))
}

fn to_json(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    Ok(cx.h.string(&to_text(date, cal, ShowCalendar::Auto)))
}

fn to_locale_string(cx: &mut Cx<'_>) -> R<Val> {
    this(cx)?;
    let (this, locales, options) = (cx.this, cx.arg(0), cx.arg(1));
    cx.h.locale_string(this, locales, options)
}

fn value_of(_: &mut Cx<'_>) -> R<Val> {
    Err(Error::type_("Do not use Temporal.PlainDate.prototype.valueOf; use Temporal.PlainDate.prototype.compare for comparison."))
}

/// Los campos que `toPlainDate` pide al objeto que completa un mes o un dia.
pub const COMPLETE_DAY: u16 = DAY;
pub const COMPLETE_YEAR: u16 = YEAR;
pub const YEAR_MONTH_FIELDS: u16 = MONTH | MONTH_CODE | YEAR;

pub const CLASS: ClassDef = ClassDef {
    name: "PlainDate",
    tag: "Temporal.PlainDate",
    constructor: Some(("PlainDate", 3, construct)),
    statics: &[("from", 1, from), ("compare", 2, compare)],
    methods: &[
        ("toPlainYearMonth", 0, to_year_month),
        ("toPlainMonthDay", 0, to_month_day),
        ("add", 1, add),
        ("subtract", 1, subtract),
        ("with", 1, with),
        ("withCalendar", 1, with_calendar),
        ("until", 1, until),
        ("since", 1, since),
        ("equals", 1, equals),
        ("toPlainDateTime", 0, to_date_time),
        ("toZonedDateTime", 1, to_zoned),
        ("toString", 0, to_string),
        ("toLocaleString", 0, to_locale_string),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
    ],
    getters: GETTERS,
};
