//! Diferencias entre fechas, horas e instantes y su redondeo respecto a una fecha de partida
//! (`RoundRelativeDuration` de la norma).

use crate::calendar::Calendar;
use crate::duration::{DateDur, Internal, MAX_TIME_DURATION, add_days_to_time, add_time};
use crate::iso::{DateTime, IsoDate, check_instant};
use crate::num::{RoundingMode, ratio_to_f64, round_to_increment};
use crate::units::{NS_PER_DAY, Unit};
use crate::zone::{Disambiguation, TimeZone};
use crate::{Error, R};

/// Como se redondea un resultado.
#[derive(Clone, Copy)]
pub struct Rounding {
    pub largest: Unit,
    pub smallest: Unit,
    pub increment: u64,
    pub mode: RoundingMode,
}

impl Rounding {
    fn is_exact(&self) -> bool {
        self.smallest == Unit::Nanosecond && self.increment == 1
    }
}

/// RoundTimeDuration: a un multiplo de `increment` unidades de dia o menores.
pub fn round_time(time: i128, increment: u64, unit: Unit, mode: RoundingMode) -> R<i128> {
    round_time_to(time, unit.nanos().saturating_mul(i128::from(increment)), mode)
}

fn round_time_to(time: i128, increment: i128, mode: RoundingMode) -> R<i128> {
    let r = round_to_increment(time, increment, mode);
    if r.unsigned_abs() > MAX_TIME_DURATION as u128 {
        return Err(Error::range("rounded duration is out of range"));
    }
    Ok(r)
}

/// TotalTimeDuration.
pub fn total_time(time: i128, unit: Unit) -> f64 {
    ratio_to_f64(time, unit.nanos())
}

/// DifferenceInstant.
pub fn instants(a: i128, b: i128, r: &Rounding) -> R<Internal> {
    Ok(Internal { time: round_time(b - a, r.increment, r.smallest, r.mode)?, ..Internal::default() })
}

/// DifferenceISODateTime.
fn date_times(a: DateTime, b: DateTime, cal: Calendar, largest: Unit) -> R<Internal> {
    let mut time = b.time.nanos() - a.time.nanos();
    let time_sign = time.signum() as i64;
    let date_sign = b.date.cmp(&a.date) as i64;
    let mut end = b.date;
    // El tiempo y la fecha deben tener el mismo signo.
    if time_sign == -date_sign && time_sign != 0 {
        end = end.add_days(time_sign)?;
        time = add_days_to_time(time, -time_sign)?;
    }
    let mut date = cal.date_until(a.date, end, largest.larger(Unit::Day))?;
    if !largest.is_date() {
        time = add_days_to_time(time, date.days)?;
        date.days = 0;
    }
    Ok(Internal { date, time })
}

/// DifferenceZonedDateTime.
fn zoned(a: i128, b: i128, tz: &TimeZone, cal: Calendar, largest: Unit) -> R<Internal> {
    if a == b {
        return Ok(Internal::default());
    }
    let start = tz.local(a)?;
    let end = tz.local(b)?;
    if start.date == end.date {
        return Ok(Internal { time: b - a, ..Internal::default() });
    }
    let sign: i64 = if b > a { 1 } else { -1 };
    let max = if sign == 1 { 2 } else { 1 };
    let mut correction = i64::from((end.time.nanos() - start.time.nanos()).signum() as i64 == -sign);
    let mut middle = start.date;
    let mut time = 0;
    while correction <= max {
        middle = end.date.add_days(-correction * sign)?;
        let ns = tz.epoch_nanos(DateTime::new(middle, start.time), Disambiguation::Compatible)?;
        time = b - ns;
        if i64::from(time.signum() as i8) != -sign {
            break;
        }
        correction += 1;
    }
    let date = cal.date_until(start.date, middle, largest.larger(Unit::Day))?;
    Ok(Internal { date, time })
}

/// El punto de partida de un redondeo relativo.
struct Anchor<'a> {
    date_time: DateTime,
    tz: Option<&'a TimeZone>,
    cal: Calendar,
}

impl Anchor<'_> {
    /// El instante de la fecha de partida mas unas unidades de calendario.
    fn shifted(&self, dur: DateDur) -> R<i128> {
        let date = self.cal.date_add(self.date_time.date, dur, false)?;
        self.nanos_of(date)
    }

    fn nanos_of(&self, date: IsoDate) -> R<i128> {
        let dt = DateTime::new(date, self.date_time.time);
        match self.tz {
            None => Ok(dt.utc_nanos()),
            Some(tz) => tz.epoch_nanos(dt, Disambiguation::Compatible),
        }
    }
}

struct Nudged {
    duration: Internal,
    /// El total con decimales, para `total`.
    total: f64,
    ns: i128,
    expanded: bool,
}

/// El multiplo de `increment` hacia cero.
fn truncate(v: i64, increment: i64) -> i64 {
    v / increment * increment
}

/// NudgeToCalendarUnit: redondea a anos, meses, semanas o dias de calendario, de duracion
/// variable.
fn nudge_calendar(anchor: &Anchor<'_>, sign: i64, dur: Internal, origin: i128, dest: i128, r: &Rounding) -> R<Nudged> {
    let inc = i64::try_from(r.increment).map_err(|_| Error::range("rounding increment is out of range"))?;
    let date = dur.date;
    let step = inc * sign;
    // Los dos candidatos que rodean al destino.
    let window = |shift: bool| -> R<(i64, DateDur, DateDur, i128, i128)> {
        let pick = |v: i64| truncate(v, inc) + if shift { step } else { 0 };
        let (r1, start, end) = match r.smallest {
            Unit::Year => {
                let r1 = pick(date.years);
                (r1, DateDur::new(r1, 0, 0, 0)?, DateDur::new(r1 + step, 0, 0, 0)?)
            }
            Unit::Month => {
                let r1 = pick(date.months);
                (r1, DateDur::new(date.years, r1, 0, 0)?, DateDur::new(date.years, r1 + step, 0, 0)?)
            }
            Unit::Week => {
                let base = DateDur { weeks: 0, days: 0, ..date };
                let from = anchor.cal.date_add(anchor.date_time.date, base, false)?;
                let to = from.add_days(date.days)?;
                let inside = anchor.cal.date_until(from, to, Unit::Week)?;
                let r1 = pick(date.weeks.saturating_add(inside.weeks));
                (r1, DateDur::new(date.years, date.months, r1, 0)?, DateDur::new(date.years, date.months, r1 + step, 0)?)
            }
            _ => {
                let r1 = pick(date.days);
                (r1, DateDur::new(date.years, date.months, date.weeks, r1)?, DateDur::new(date.years, date.months, date.weeks, r1 + step)?)
            }
        };
        let start_ns = if r1 == 0 && start.sign() == 0 { origin } else { anchor.shifted(start)? };
        let end_ns = anchor.shifted(end)?;
        Ok((r1, start, end, start_ns, end_ns))
    };
    let inside = |a: i128, b: i128| if sign == 1 { a <= dest && dest <= b } else { b <= dest && dest <= a };
    let mut expanded = false;
    let mut w = window(false)?;
    if !inside(w.3, w.4) {
        w = window(true)?;
        expanded = true;
    }
    let (r1, start, end, start_ns, end_ns) = w;
    let span = end_ns - start_ns;
    let done = dest - start_ns;
    if span == 0 || !inside(start_ns, end_ns) {
        return Err(Error::range("cannot round relative to this date"));
    }
    // total = r1 + progreso * paso, con un solo redondeo.
    let total = ratio_to_f64(i128::from(r1).saturating_mul(span).saturating_add(done.saturating_mul(i128::from(step))), span);
    let up = done == span || {
        let (part, whole) = (done.unsigned_abs(), span.unsigned_abs());
        part != 0 && r.mode.rounds_up(sign < 0, part, whole - part, (r1 / inc) % 2 != 0)
    };
    let (date, ns) = if up { (end, end_ns) } else { (start, start_ns) };
    Ok(Nudged { duration: Internal { date, time: 0 }, total, ns, expanded: expanded || up })
}

/// NudgeToZonedTime: redondea el tiempo de un dia de zona, que puede no durar 24 horas.
fn nudge_zoned(anchor: &Anchor<'_>, sign: i64, dur: Internal, r: &Rounding) -> R<Nudged> {
    let start = anchor.cal.date_add(anchor.date_time.date, dur.date, false)?;
    let start_ns = anchor.nanos_of(start)?;
    let end_ns = anchor.nanos_of(start.add_days(sign)?)?;
    let span = end_ns - start_ns;
    let unit = r.smallest.nanos().saturating_mul(i128::from(r.increment));
    let mut time = round_time_to(dur.time, unit, r.mode)?;
    let beyond = add_time(time, -span)?;
    let mut days = dur.date.days;
    let expanded = i64::from(beyond.signum() as i8) != -sign;
    let ns = if expanded {
        days += sign;
        time = round_time_to(beyond, unit, r.mode)?;
        end_ns + time
    } else {
        start_ns + time
    };
    let date = DateDur::new(dur.date.years, dur.date.months, dur.date.weeks, days)?;
    Ok(Nudged { duration: Internal { date, time }, total: 0.0, ns, expanded })
}

/// NudgeToDayOrTime.
fn nudge_time(dur: Internal, dest: i128, r: &Rounding) -> R<Nudged> {
    let time = add_days_to_time(dur.time, dur.date.days)?;
    let rounded = round_time_to(time, r.smallest.nanos().saturating_mul(i128::from(r.increment)), r.mode)?;
    let diff = rounded - time;
    let whole = (time / NS_PER_DAY) as i64;
    let rounded_whole = (rounded / NS_PER_DAY) as i64;
    let delta = rounded_whole - whole;
    let expanded = delta.signum() == time.signum() as i64 && delta != 0;
    let (mut days, mut rest) = (0, rounded);
    if r.largest.is_date() {
        days = rounded_whole;
        rest = rounded - i128::from(rounded_whole) * NS_PER_DAY;
    }
    let date = DateDur::new(dur.date.years, dur.date.months, dur.date.weeks, days)?;
    Ok(Nudged { duration: Internal { date, time: rest }, total: 0.0, ns: dest + diff, expanded })
}

/// BubbleRelativeDuration: lo redondeado puede completar la unidad de arriba.
fn bubble(anchor: &Anchor<'_>, sign: i64, mut dur: Internal, nudged: i128, largest: Unit, smallest: Unit) -> R<Internal> {
    if smallest == largest {
        return Ok(dur);
    }
    let mut index = smallest as usize;
    while index > largest as usize {
        index -= 1;
        let unit = Unit::ALL[index];
        if unit == Unit::Week && largest != Unit::Week {
            continue;
        }
        let d = dur.date;
        let end = match unit {
            Unit::Year => DateDur::new(d.years + sign, 0, 0, 0)?,
            Unit::Month => DateDur::new(d.years, d.months + sign, 0, 0)?,
            _ => DateDur::new(d.years, d.months, d.weeks + sign, 0)?,
        };
        let end_ns = anchor.shifted(end)?;
        if (nudged - end_ns).signum() as i64 != -sign {
            dur = Internal { date: end, time: 0 };
        } else {
            break;
        }
    }
    Ok(dur)
}

fn round_relative(anchor: &Anchor<'_>, dur: Internal, origin: i128, dest: i128, r: &Rounding) -> R<Internal> {
    let irregular = r.smallest.is_calendar() || (anchor.tz.is_some() && r.smallest == Unit::Day);
    let sign: i64 = if dur.sign() < 0 { -1 } else { 1 };
    let nudged = if irregular {
        nudge_calendar(anchor, sign, dur, origin, dest, r)?
    } else if anchor.tz.is_some() {
        nudge_zoned(anchor, sign, dur, r)?
    } else {
        nudge_time(dur, dest, r)?
    };
    if nudged.expanded && r.smallest != Unit::Week {
        return bubble(anchor, sign, nudged.duration, nudged.ns, r.largest, r.smallest.larger(Unit::Day));
    }
    Ok(nudged.duration)
}

fn total_relative(anchor: &Anchor<'_>, dur: Internal, origin: i128, dest: i128, unit: Unit) -> R<f64> {
    if unit.is_calendar() || (anchor.tz.is_some() && unit == Unit::Day) {
        let sign: i64 = if dur.sign() < 0 { -1 } else { 1 };
        let r = Rounding { largest: unit, smallest: unit, increment: 1, mode: RoundingMode::Trunc };
        return Ok(nudge_calendar(anchor, sign, dur, origin, dest, &r)?.total);
    }
    Ok(total_time(add_days_to_time(dur.time, dur.date.days)?, unit))
}

/// DifferencePlainDateTimeWithRounding.
pub fn plain_rounded(a: DateTime, b: DateTime, cal: Calendar, r: &Rounding) -> R<Internal> {
    if a == b {
        return Ok(Internal::default());
    }
    a.check_limits()?;
    b.check_limits()?;
    let diff = date_times(a, b, cal, r.largest)?;
    if r.is_exact() {
        return Ok(diff);
    }
    let anchor = Anchor { date_time: a, tz: None, cal };
    round_relative(&anchor, diff, a.utc_nanos(), b.utc_nanos(), r)
}

/// DifferencePlainDateTimeWithTotal.
pub fn plain_total(a: DateTime, b: DateTime, cal: Calendar, unit: Unit) -> R<f64> {
    if a == b {
        return Ok(0.0);
    }
    a.check_limits()?;
    b.check_limits()?;
    let diff = date_times(a, b, cal, unit)?;
    if unit == Unit::Nanosecond {
        return Ok(total_time(diff.time, unit));
    }
    let anchor = Anchor { date_time: a, tz: None, cal };
    total_relative(&anchor, diff, a.utc_nanos(), b.utc_nanos(), unit)
}

/// El redondeo de una diferencia de fechas sin hora (`until` y `since` de fechas y meses).
pub fn dates_rounded(diff: DateDur, a: IsoDate, b: IsoDate, cal: Calendar, r: &Rounding) -> R<Internal> {
    let dur = Internal { date: diff, time: 0 };
    if r.smallest == Unit::Day && r.increment == 1 {
        return Ok(dur);
    }
    let midnight = crate::iso::Time::default();
    let start = DateTime::new(a, midnight);
    let anchor = Anchor { date_time: start, tz: None, cal };
    round_relative(&anchor, dur, start.utc_nanos(), DateTime::new(b, midnight).utc_nanos(), r)
}

/// DifferenceZonedDateTimeWithRounding.
pub fn zoned_rounded(a: i128, b: i128, tz: &TimeZone, cal: Calendar, r: &Rounding) -> R<Internal> {
    if !r.largest.is_date() {
        return instants(a, b, r);
    }
    let diff = zoned(a, b, tz, cal, r.largest)?;
    if r.is_exact() {
        return Ok(diff);
    }
    let anchor = Anchor { date_time: tz.local(a)?, tz: Some(tz), cal };
    round_relative(&anchor, diff, a, b, r)
}

/// DifferenceZonedDateTimeWithTotal.
pub fn zoned_total(a: i128, b: i128, tz: &TimeZone, cal: Calendar, unit: Unit) -> R<f64> {
    if !unit.is_date() {
        return Ok(total_time(b - a, unit));
    }
    let diff = zoned(a, b, tz, cal, unit)?;
    let anchor = Anchor { date_time: tz.local(a)?, tz: Some(tz), cal };
    total_relative(&anchor, diff, a, b, unit)
}

/// AddInstant.
pub fn add_instant(ns: i128, time: i128) -> R<i128> {
    check_instant(ns.saturating_add(time))
}

/// AddZonedDateTime.
pub fn add_zoned(ns: i128, tz: &TimeZone, cal: Calendar, dur: Internal, reject: bool) -> R<i128> {
    if dur.date.sign() == 0 {
        return add_instant(ns, dur.time);
    }
    let local = tz.local(ns)?;
    let date = cal.date_add(local.date, dur.date, reject)?;
    let middle = DateTime::new(date, local.time).check_limits()?;
    add_instant(tz.epoch_nanos(middle, Disambiguation::Compatible)?, dur.time)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iso::Time;

    fn dt(y: i32, m: u8, d: u8, h: u8) -> DateTime {
        DateTime::new(IsoDate { year: y, month: m, day: d }, Time { hour: h, ..Time::default() })
    }

    #[test]
    fn rounding_relative_to_a_date() {
        let r = |smallest, increment, mode| Rounding { largest: Unit::Year, smallest, increment, mode };
        let out = plain_rounded(dt(2020, 1, 1, 0), dt(2021, 12, 31, 12), Calendar::Iso, &r(Unit::Month, 1, RoundingMode::HalfExpand)).unwrap();
        assert_eq!(out.date, DateDur { years: 2, ..DateDur::default() });
        let half = plain_total(dt(2024, 2, 1, 0), dt(2024, 2, 15, 12), Calendar::Iso, Unit::Month).unwrap();
        assert_eq!(half, 0.5);
    }

    #[test]
    fn zoned_days_are_not_always_24_hours() {
        let z = crate::zone::tests::madrid();
        let a = z.epoch_nanos(dt(2024, 3, 30, 12), Disambiguation::Compatible).unwrap();
        let b = z.epoch_nanos(dt(2024, 3, 31, 12), Disambiguation::Compatible).unwrap();
        assert_eq!((b - a) / 3_600_000_000_000, 23);
        assert_eq!(zoned_total(a, b, &z, Calendar::Iso, Unit::Day).unwrap(), 1.0);
        assert_eq!(zoned_total(a, b, &z, Calendar::Iso, Unit::Hour).unwrap(), 23.0);
    }

    #[test]
    fn huge_increments_are_bounded() {
        let r = Rounding { largest: Unit::Year, smallest: Unit::Day, increment: 1_000_000_000, mode: RoundingMode::Expand };
        // Los dias no pasan por el calendario: mil millones caben en una duracion.
        assert!(plain_rounded(dt(2020, 1, 1, 0), dt(2020, 1, 2, 0), Calendar::Iso, &r).is_ok());
        let r = Rounding { smallest: Unit::Year, ..r };
        assert!(plain_rounded(dt(2020, 1, 1, 0), dt(2020, 1, 2, 0), Calendar::Iso, &r).is_err());
    }
}
