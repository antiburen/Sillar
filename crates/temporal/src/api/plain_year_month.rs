//! `Temporal.PlainYearMonth`.

use super::options::Options;
use super::plain_date::{COMPLETE_DAY, YEAR_MONTH_FIELDS, calendar_getter, constructor_date, make_duration};
use super::{ClassDef, Cx, Func};
use crate::calendar::{Calendar, FieldsFor};
use crate::diff;
use crate::duration::{DateDur, Internal};
use crate::format::{self, ShowCalendar};
use crate::iso::IsoDate;
use crate::units::Unit;
use crate::{Error, R, Slot, Type, Val};

fn this(cx: &mut Cx<'_>) -> R<(IsoDate, Calendar)> {
    match cx.h.slot(cx.this) {
        Some(Slot::YearMonth(d, c)) => Ok((d, c)),
        _ => Err(Error::type_("this is not a Temporal.PlainYearMonth")),
    }
}

fn make(cx: &mut Cx<'_>, date: IsoDate, cal: Calendar) -> R<Val> {
    cx.h.create(Slot::YearMonth(date, cal), None)
}

fn construct(cx: &mut Cx<'_>) -> R<Val> {
    let (y, m) = (cx.arg(0), cx.arg(1));
    let y = cx.integer(y)?;
    let m = cx.integer(m)?;
    let cal = cx.calendar_arg(2)?;
    let day = cx.integer_or(3, 1.0)?;
    let date = constructor_date(y, m, day)?;
    if !date.year_month_within_limits() {
        return Err(Error::range("year-month is outside of supported range"));
    }
    cx.h.create(Slot::YearMonth(date, cal), cx.new_target)
}

fn from(cx: &mut Cx<'_>) -> R<Val> {
    let (item, options) = (cx.arg(0), cx.arg(1));
    let (date, cal) = cx.year_month_arg(item, options)?;
    make(cx, date, cal)
}

fn compare(cx: &mut Cx<'_>) -> R<Val> {
    let (a, b) = (cx.arg(0), cx.arg(1));
    let none = cx.h.undefined();
    let a = cx.year_month_arg(a, none)?.0;
    let b = cx.year_month_arg(b, none)?.0;
    Ok(cx.h.number(f64::from(a.cmp(&b) as i8)))
}

fn with(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    let (like, options) = (cx.arg(0), cx.arg(1));
    cx.partial_object(like)?;
    let fields = cal.fields(date, FieldsFor::YearMonth);
    let bag = cx.fields(like, cal, YEAR_MONTH_FIELDS, true, false)?;
    let fields = fields.merge(&bag.date);
    let o = cx.options(options)?;
    let reject = cx.overflow(o)?;
    let out = cal.year_month_from_fields(&fields, reject)?;
    make(cx, out, cal)
}

/// El primer dia del mes.
fn first_day(date: IsoDate, cal: Calendar) -> R<IsoDate> {
    let mut fields = cal.fields(date, FieldsFor::YearMonth);
    fields.day = Some(1.0);
    cal.date_from_fields(&fields, false)
}

fn shift(cx: &mut Cx<'_>, negate: bool) -> R<Val> {
    let (date, cal) = this(cx)?;
    let (arg, options) = (cx.arg(0), cx.arg(1));
    let mut d = cx.duration_arg(arg)?;
    if negate {
        d = d.negated();
    }
    let o = cx.options(options)?;
    let reject = cx.overflow(o)?;
    if d.0[2..].iter().any(|v| *v != 0.0) {
        return Err(Error::range("only years and months can be added to a year-month"));
    }
    let start = first_day(date, cal)?;
    let dur = DateDur { years: d.date().years, months: d.date().months, ..DateDur::default() };
    let added = cal.date_add(start, dur, reject)?;
    let fields = cal.fields(added, FieldsFor::YearMonth);
    let out = cal.year_month_from_fields(&fields, reject)?;
    make(cx, out, cal)
}

fn add(cx: &mut Cx<'_>) -> R<Val> {
    shift(cx, false)
}

fn subtract(cx: &mut Cx<'_>) -> R<Val> {
    shift(cx, true)
}

fn difference(cx: &mut Cx<'_>, since: bool) -> R<Val> {
    let (date, cal) = this(cx)?;
    let (other, options) = (cx.arg(0), cx.arg(1));
    let none = cx.h.undefined();
    let (other, other_cal) = cx.year_month_arg(other, none)?;
    if cal != other_cal {
        return Err(Error::range("cannot compute a difference between months of different calendars"));
    }
    let months: fn(Unit) -> bool = |u| u <= Unit::Month;
    let r = cx.difference_settings(options, since, months, Unit::Month, Unit::Year)?;
    let mut internal = Internal::default();
    if date != other {
        let a = first_day(date, cal)?;
        let b = first_day(other, cal)?;
        let diff = cal.date_until(a, b, r.largest)?;
        let diff = DateDur { years: diff.years, months: diff.months, ..DateDur::default() };
        internal = Internal { date: diff, time: 0 };
        if r.smallest != Unit::Month || r.increment != 1 {
            internal = diff::dates_rounded(diff, a, b, cal, &r)?;
        }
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
    let other = cx.year_month_arg(other, none)?;
    Ok(cx.h.boolean(other == (date, cal)))
}

fn text(date: IsoDate, cal: Calendar, show: ShowCalendar) -> String {
    let mut s = format!("{}-{:02}", format::year(date.year), date.month);
    if cal != Calendar::Iso || matches!(show, ShowCalendar::Always | ShowCalendar::Critical) {
        s.push_str(&format!("-{:02}", date.day));
    }
    s + &format::calendar(cal, show)
}

fn to_string(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    let arg = cx.arg(0);
    let o: Options = cx.options(arg)?;
    let show = cx.show_calendar(o)?;
    Ok(cx.h.string(&text(date, cal, show)))
}

fn to_json(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    Ok(cx.h.string(&text(date, cal, ShowCalendar::Auto)))
}

fn to_locale_string(cx: &mut Cx<'_>) -> R<Val> {
    this(cx)?;
    let (this, locales, options) = (cx.this, cx.arg(0), cx.arg(1));
    cx.h.locale_string(this, locales, options)
}

fn value_of(_: &mut Cx<'_>) -> R<Val> {
    Err(Error::type_("Do not use Temporal.PlainYearMonth.prototype.valueOf; use Temporal.PlainYearMonth.prototype.compare for comparison."))
}

fn to_date(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    let item = cx.arg(0);
    if cx.h.type_of(item) != Type::Object {
        return Err(Error::type_("argument must be an object"));
    }
    let fields = cal.fields(date, FieldsFor::YearMonth);
    let bag = cx.fields(item, cal, COMPLETE_DAY, false, false)?;
    let out = cal.date_from_fields(&fields.merge(&bag.date), false)?;
    cx.h.create(Slot::Date(out, cal), None)
}

const GETTERS: &[(&str, Func)] = &[
    calendar_getter!("calendarId", this, CalendarId),
    calendar_getter!("era", this, Era),
    calendar_getter!("eraYear", this, EraYear),
    calendar_getter!("year", this, Year),
    calendar_getter!("month", this, Month),
    calendar_getter!("monthCode", this, MonthCode),
    calendar_getter!("daysInYear", this, DaysInYear),
    calendar_getter!("daysInMonth", this, DaysInMonth),
    calendar_getter!("monthsInYear", this, MonthsInYear),
    calendar_getter!("inLeapYear", this, InLeapYear),
];

pub const CLASS: ClassDef = ClassDef {
    name: "PlainYearMonth",
    tag: "Temporal.PlainYearMonth",
    constructor: Some(("PlainYearMonth", 2, construct)),
    statics: &[("from", 1, from), ("compare", 2, compare)],
    methods: &[
        ("with", 1, with),
        ("add", 1, add),
        ("subtract", 1, subtract),
        ("until", 1, until),
        ("since", 1, since),
        ("equals", 1, equals),
        ("toLocaleString", 0, to_locale_string),
        ("toString", 0, to_string),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
        ("toPlainDate", 1, to_date),
    ],
    getters: GETTERS,
};
