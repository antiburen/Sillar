//! Los objetos de `Temporal` en `Intl.DateTimeFormat`: cada tipo usa de las opciones los campos
//! que tiene.

use super::slot_of;
use crate::builtins::date::time_clip;
use crate::builtins::*;
use crate::intl::datetime::{DateFormat, Skeleton, Zone, create, create_in, offset_name, parse_zone, skeleton, time_arg};
use crate::intl::join;
use sillar_temporal::units::NS_PER_DAY;
use sillar_temporal::{Calendar, Slot, TimeZone};
use std::rc::Rc;

/// Lo que reciben `format` y sus hermanos.
enum Formattable {
    Number(f64),
    Temporal(Slot),
}

/// ToDateTimeFormattable: una duracion no es una fecha y se convierte a numero como cualquiera.
fn formattable(rt: &mut Runtime, v: Value) -> Res<Formattable> {
    match slot_of(rt, v) {
        Some(s) if !matches!(s, Slot::Duration(_)) => Ok(Formattable::Temporal(s.clone())),
        _ => Ok(Formattable::Number(rt.to_number(v)?)),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Date,
    YearMonth,
    MonthDay,
    Time,
    DateTime,
    Instant,
    Zoned,
}

fn shape(s: &Slot) -> Option<Shape> {
    Some(match s {
        Slot::Duration(_) => return None,
        Slot::Instant(_) => Shape::Instant,
        Slot::Date(..) => Shape::Date,
        Slot::Time(_) => Shape::Time,
        Slot::DateTime(..) => Shape::DateTime,
        Slot::YearMonth(..) => Shape::YearMonth,
        Slot::MonthDay(..) => Shape::MonthDay,
        Slot::Zoned(..) => Shape::Zoned,
    })
}

/// El instante (ms) con el que se escribe un valor; para los que no tienen zona, como si fuera
/// de UTC.
fn millis(s: &Slot) -> f64 {
    let ns = match s {
        Slot::Duration(_) => 0,
        Slot::Instant(ns) | Slot::Zoned(ns, ..) => *ns,
        Slot::Time(t) => t.nanos(),
        Slot::DateTime(dt, _) => dt.utc_nanos(),
        // A mediodia: ninguna cuenta lo lleva a otro dia.
        Slot::Date(d, _) | Slot::YearMonth(d, _) | Slot::MonthDay(d, _) => i128::from(d.epoch_days()) * NS_PER_DAY + NS_PER_DAY / 2,
    };
    ns.div_euclid(1_000_000) as f64
}

/// Los formatos de `Temporal`, que salen de uno de `Intl.DateTimeFormat`.
trait ByShape {
    fn variant(&self, shape: Shape) -> Option<DateFormat>;
    fn temporal(&self, rt: &mut Runtime, value: &Slot) -> Res<(DateFormat, f64)>;
}

impl ByShape for DateFormat {
    /// El formato para un tipo de `Temporal`; `None` si las opciones solo piden campos que el
    /// tipo no tiene.
    fn variant(&self, shape: Shape) -> Option<DateFormat> {
        let mut f = self.clone();
        f.date_pat.clear();
        f.time_pat.clear();
        if !matches!(shape, Shape::Instant | Shape::Zoned) {
            f.zone = Zone::Utc;
        }
        let date_only = matches!(shape, Shape::Date | Shape::YearMonth | Shape::MonthDay);
        if self.date_style.is_some() || self.time_style.is_some() {
            if date_only {
                self.date_style?;
                f.time_style = None;
            }
            if shape == Shape::Time {
                self.time_style?;
                f.date_style = None;
            }
            f.hour_cycle = f.time_style.map(|_| self.hour_default);
            f.build_from_styles();
            let keep: &[char] = match shape {
                Shape::YearMonth => &['G', 'y', 'M'],
                Shape::MonthDay => &['M', 'd'],
                _ => &[],
            };
            if !keep.is_empty() {
                let want: Skeleton = skeleton(&f.date_pat).into_iter().filter(|w| keep.contains(&w.0)).collect();
                f.date_pat = f.best(&want);
            }
            // Una hora sin zona no la nombra.
            if matches!(shape, Shape::Time | Shape::DateTime) {
                let fields = skeleton(&f.time_pat);
                if fields.iter().any(|x| x.0 == 'z') {
                    let want: Skeleton = fields.into_iter().filter(|x| x.0 != 'z').collect();
                    f.time_pat = f.best(&want);
                }
            }
            return Some(f);
        }
        let asked = &self.asked;
        let date = asked.weekday.is_some() || asked.year.is_some() || asked.month.is_some() || asked.day.is_some();
        let time = asked.day_period.is_some() || asked.hour.is_some() || asked.minute.is_some() || asked.second.is_some() || asked.fraction.is_some();
        let present = match shape {
            Shape::Date => date,
            Shape::YearMonth => asked.year.is_some() || asked.month.is_some(),
            Shape::MonthDay => asked.month.is_some() || asked.day.is_some(),
            Shape::Time => time,
            _ => date || time,
        };
        // Un instante y una fecha de zona heredan todas las opciones; los demas, solo las suyas.
        let inherit = matches!(shape, Shape::Instant | Shape::Zoned);
        if !present && (date || time) && !inherit {
            return None;
        }
        let mut w = asked.clone();
        if !inherit {
            w.zone_name = None;
            if date_only {
                (w.day_period, w.hour, w.minute, w.second, w.fraction) = (None, None, None, None, None);
            }
            match shape {
                Shape::YearMonth => (w.weekday, w.day) = (None, None),
                Shape::MonthDay => (w.weekday, w.year, w.era) = (None, None, None),
                Shape::Time => (w.weekday, w.year, w.month, w.day, w.era) = (None, None, None, None, None),
                _ => {}
            }
        }
        if !present {
            let numeric = Some("numeric");
            if !matches!(shape, Shape::Time | Shape::MonthDay) {
                w.year = numeric;
            }
            if shape != Shape::Time {
                w.month = numeric;
            }
            if !matches!(shape, Shape::Time | Shape::YearMonth) {
                w.day = numeric;
            }
            if !date_only {
                (w.hour, w.minute, w.second) = (numeric, numeric, numeric);
            }
            if shape == Shape::Zoned && w.zone_name.is_none() {
                w.zone_name = Some("short");
            }
        }
        f.hour_cycle = w.hour.map(|_| self.hour_default);
        f.want = w;
        f.build_from_fields();
        Some(f)
    }

    /// HandleDateTimeValue para un objeto de `Temporal`: el formato que le toca y su instante.
    fn temporal(&self, rt: &mut Runtime, value: &Slot) -> Res<(DateFormat, f64)> {
        if let Some(c) = value.calendar() {
            // Un mes o un dia sueltos solo significan algo en su calendario; las fechas ISO se
            // pueden escribir en cualquiera.
            let strict = matches!(value, Slot::YearMonth(..) | Slot::MonthDay(..));
            if c.id() != self.calendar && (strict || c != Calendar::Iso) {
                return Err(rt.range_err(&format!("Calendar {} does not match the formatter's calendar {}", c.id(), self.calendar)));
            }
        }
        match shape(value).and_then(|s| self.variant(s)) {
            Some(f) => Ok((f, millis(value))),
            None => Err(rt.type_err("Invalid argument for Temporal object")),
        }
    }
}

/// El formato y el instante de un argumento de `format` o `formatToParts`.
pub(crate) fn value_arg(rt: &mut Runtime, f: &Rc<DateFormat>, v: Value) -> Res<(Rc<DateFormat>, f64)> {
    if !v.is_undefined()
        && let Formattable::Temporal(s) = formattable(rt, v)?
    {
        if matches!(s, Slot::Zoned(..)) {
            return Err(rt.type_err("Invalid argument for Temporal [object Temporal.ZonedDateTime]"));
        }
        let (f, t) = f.temporal(rt, &s)?;
        return Ok((Rc::new(f), t));
    }
    let t = time_arg(rt, v)?;
    Ok((f.clone(), t))
}

/// El formato y los dos instantes de `formatRange`.
pub(crate) fn range_args(rt: &mut Runtime, f: &Rc<DateFormat>, a: Value, b: Value) -> Res<(Rc<DateFormat>, f64, f64)> {
    let x = formattable(rt, a)?;
    let y = formattable(rt, b)?;
    match (x, y) {
        (Formattable::Number(x), Formattable::Number(y)) => {
            let (x, y) = (time_clip(x), time_clip(y));
            if x.is_nan() || y.is_nan() {
                return Err(rt.range_err("Invalid time value"));
            }
            Ok((f.clone(), x, y))
        }
        (Formattable::Temporal(a), Formattable::Temporal(b)) if shape(&a) == shape(&b) && !matches!(a, Slot::Zoned(..)) => {
            let (_, y) = f.temporal(rt, &b)?;
            let (f, x) = f.temporal(rt, &a)?;
            Ok((Rc::new(f), x, y))
        }
        _ => Err(rt.type_err("startDate and endDate must be of the same type")),
    }
}

/// `toLocaleString` de los objetos de `Temporal`.
pub(crate) fn temporal_to_locale_string(rt: &mut Runtime, this: Value, locales: Value, options: Value) -> Res<Value> {
    let Some(value) = slot_of(rt, this).cloned() else { return Err(rt.type_err("this is not a Temporal object")) };
    if let Slot::Duration(d) = value {
        return crate::intl::duration::to_locale_string(rt, d.0, locales, options);
    }
    let kind = match value {
        Slot::Date(..) | Slot::YearMonth(..) | Slot::MonthDay(..) => 0,
        Slot::Time(_) => 1,
        _ => 2,
    };
    let (f, t) = if let Slot::Zoned(_, tz, cal) = &value {
        let zone = match tz {
            TimeZone::Offset(m) => (Zone::Offset(*m), offset_name(*m)),
            TimeZone::Named(z) => match parse_zone(rt, &z.id) {
                Some(found) => found,
                None => return Err(rt.range_err(&format!("Invalid time zone specified: {}", z.id))),
            },
        };
        let f = create_in(rt, locales, options, kind, kind, Some(zone))?;
        if *cal != Calendar::Iso && cal.id() != f.calendar {
            return Err(rt.range_err("Calendar does not match the formatter's calendar"));
        }
        let Some(f) = f.variant(Shape::Zoned) else { return Err(rt.type_err("Invalid argument for Temporal object")) };
        (f, millis(&value))
    } else {
        create(rt, locales, options, kind, kind)?.temporal(rt, &value)?
    };
    let s = join(&f.parts(rt, t));
    Ok(rt.str(&s))
}
