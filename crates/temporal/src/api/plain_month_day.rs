//! `Temporal.PlainMonthDay`.

use super::convert::DATE_FIELDS;
use super::options::Options;
use super::plain_date::{COMPLETE_YEAR, calendar_getter, constructor_date};
use super::{ClassDef, Cx, Func};
use crate::calendar::{Calendar, FieldsFor};
use crate::format::{self, ShowCalendar};
use crate::iso::IsoDate;
use crate::{Error, R, Slot, Type, Val};

fn this(cx: &mut Cx<'_>) -> R<(IsoDate, Calendar)> {
    match cx.h.slot(cx.this) {
        Some(Slot::MonthDay(d, c)) => Ok((d, c)),
        _ => Err(Error::type_("this is not a Temporal.PlainMonthDay")),
    }
}

fn make(cx: &mut Cx<'_>, date: IsoDate, cal: Calendar) -> R<Val> {
    cx.h.create(Slot::MonthDay(date, cal), None)
}

fn construct(cx: &mut Cx<'_>) -> R<Val> {
    let (m, d) = (cx.arg(0), cx.arg(1));
    let m = cx.integer(m)?;
    let d = cx.integer(d)?;
    let cal = cx.calendar_arg(2)?;
    let year = cx.integer_or(3, 1972.0)?;
    let date = constructor_date(year, m, d)?.check_limits()?;
    cx.h.create(Slot::MonthDay(date, cal), cx.new_target)
}

fn from(cx: &mut Cx<'_>) -> R<Val> {
    let (item, options) = (cx.arg(0), cx.arg(1));
    let (date, cal) = cx.month_day_arg(item, options)?;
    make(cx, date, cal)
}

fn with(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    let (like, options) = (cx.arg(0), cx.arg(1));
    cx.partial_object(like)?;
    let fields = cal.fields(date, FieldsFor::MonthDay);
    let bag = cx.fields(like, cal, DATE_FIELDS, true, false)?;
    let fields = fields.merge(&bag.date);
    let o = cx.options(options)?;
    let reject = cx.overflow(o)?;
    let out = cal.month_day_from_fields(&fields, reject)?;
    make(cx, out, cal)
}

fn equals(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    let other = cx.arg(0);
    let none = cx.h.undefined();
    let other = cx.month_day_arg(other, none)?;
    Ok(cx.h.boolean(other == (date, cal)))
}

fn text(date: IsoDate, cal: Calendar, show: ShowCalendar) -> String {
    let mut s = format!("{:02}-{:02}", date.month, date.day);
    if cal != Calendar::Iso || matches!(show, ShowCalendar::Always | ShowCalendar::Critical) {
        s = format!("{}-{s}", format::year(date.year));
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
    Err(Error::type_("Do not use Temporal.PlainMonthDay.prototype.valueOf; use Temporal.PlainMonthDay.prototype.equals for comparison."))
}

fn to_date(cx: &mut Cx<'_>) -> R<Val> {
    let (date, cal) = this(cx)?;
    let item = cx.arg(0);
    if cx.h.type_of(item) != Type::Object {
        return Err(Error::type_("argument must be an object"));
    }
    let fields = cal.fields(date, FieldsFor::MonthDay);
    let bag = cx.fields(item, cal, COMPLETE_YEAR, false, false)?;
    let out = cal.date_from_fields(&fields.merge(&bag.date), false)?;
    cx.h.create(Slot::Date(out, cal), None)
}

const GETTERS: &[(&str, Func)] =
    &[calendar_getter!("calendarId", this, CalendarId), calendar_getter!("monthCode", this, MonthCode), calendar_getter!("day", this, Day)];

pub const CLASS: ClassDef = ClassDef {
    name: "PlainMonthDay",
    tag: "Temporal.PlainMonthDay",
    constructor: Some(("PlainMonthDay", 2, construct)),
    statics: &[("from", 1, from)],
    methods: &[
        ("with", 1, with),
        ("equals", 1, equals),
        ("toLocaleString", 0, to_locale_string),
        ("toString", 0, to_string),
        ("toJSON", 0, to_json),
        ("valueOf", 0, value_of),
        ("toPlainDate", 1, to_date),
    ],
    getters: GETTERS,
};
