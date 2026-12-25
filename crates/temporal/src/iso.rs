//! Fechas y horas ISO 8601 en el calendario gregoriano proleptico y sus limites.

use crate::units::NS_PER_DAY;
use crate::{Error, R};

/// Instantes representables: cien millones de dias a cada lado de 1970.
pub const NS_MAX_INSTANT: i128 = 100_000_000 * NS_PER_DAY;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct IsoDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Time {
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub ms: u16,
    pub us: u16,
    pub ns: u16,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct DateTime {
    pub date: IsoDate,
    pub time: Time,
}

pub fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

pub fn days_in_month(year: i64, month: i64) -> u8 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 31,
    }
}

/// Dias desde 1970-01-01. `month` es de 1 a 12; `day` puede salirse del mes.
pub fn epoch_days(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// La fecha de un numero de dias desde 1970. Los dias deben ser razonables (|d| < 1e12).
pub fn from_epoch_days(days: i64) -> (i64, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u8, d as u8)
}

/// Anos que se admiten en un calculo intermedio: de sobra para los limites y sin desbordar.
const YEAR_SPAN: i64 = 1_000_000;

impl IsoDate {
    pub fn new(year: i64, month: u8, day: u8) -> R<IsoDate> {
        if year.unsigned_abs() > YEAR_SPAN.unsigned_abs() {
            return Err(Error::range("date is outside the supported range"));
        }
        Ok(IsoDate { year: year as i32, month, day })
    }

    pub fn is_valid(year: i64, month: i64, day: i64) -> bool {
        (1..=12).contains(&month) && day >= 1 && day <= i64::from(days_in_month(year, month))
    }

    /// RegulateISODate.
    pub fn regulate(year: i64, month: i64, day: i64, reject: bool) -> R<IsoDate> {
        if reject {
            if !Self::is_valid(year, month, day) {
                return Err(Error::range("invalid date"));
            }
            return Self::new(year, month as u8, day as u8);
        }
        let month = month.clamp(1, 12);
        let day = day.clamp(1, i64::from(days_in_month(year, month)));
        Self::new(year, month as u8, day as u8)
    }

    pub fn epoch_days(self) -> i64 {
        epoch_days(i64::from(self.year), i64::from(self.month), i64::from(self.day))
    }

    /// La fecha de `days` dias desde 1970.
    pub fn from_days(days: i64) -> R<IsoDate> {
        if days.unsigned_abs() > 400_000_000 {
            return Err(Error::range("date is outside the supported range"));
        }
        let (y, m, d) = from_epoch_days(days);
        Self::new(y, m, d)
    }

    pub fn add_days(self, days: i64) -> R<IsoDate> {
        Self::from_days(self.epoch_days().saturating_add(days))
    }

    /// De 1 (lunes) a 7 (domingo).
    pub fn day_of_week(self) -> u8 {
        (self.epoch_days() + 3).rem_euclid(7) as u8 + 1
    }

    pub fn day_of_year(self) -> u16 {
        (self.epoch_days() - epoch_days(i64::from(self.year), 1, 1) + 1) as u16
    }

    /// Semana ISO 8601 y el ano al que pertenece.
    pub fn week_of_year(self) -> (u8, i32) {
        let weeks = |y: i64| -> i64 {
            let jan1 = (epoch_days(y, 1, 1) + 3).rem_euclid(7) + 1;
            if jan1 == 4 || (jan1 == 3 && is_leap(y)) { 53 } else { 52 }
        };
        let week = (i64::from(self.day_of_year()) - i64::from(self.day_of_week()) + 10) / 7;
        let year = i64::from(self.year);
        if week < 1 {
            (weeks(year - 1) as u8, self.year - 1)
        } else if week > weeks(year) {
            (1, self.year + 1)
        } else {
            (week as u8, self.year)
        }
    }

    /// ISODateWithinLimits.
    pub fn within_limits(self) -> bool {
        DateTime { date: self, time: Time { hour: 12, ..Time::default() } }.within_limits()
    }

    pub fn check_limits(self) -> R<IsoDate> {
        if self.within_limits() { Ok(self) } else { Err(Error::range("date is outside of supported range")) }
    }

    /// ISOYearMonthWithinLimits.
    pub fn year_month_within_limits(self) -> bool {
        let (y, m) = (self.year, self.month);
        (-271_821..=275_760).contains(&y) && !(y == -271_821 && m < 4) && !(y == 275_760 && m > 9)
    }

    /// CheckISODaysRange.
    pub fn check_days_range(self) -> R<()> {
        if self.epoch_days().unsigned_abs() > 100_000_000 {
            return Err(Error::range("date is outside of supported range"));
        }
        Ok(())
    }
}

/// BalanceISOYearMonth.
pub fn balance_year_month(year: i64, month: i64) -> (i64, i64) {
    (year.saturating_add((month - 1).div_euclid(12)), (month - 1).rem_euclid(12) + 1)
}

impl Time {
    /// Nanosegundos desde la medianoche.
    pub fn nanos(self) -> i128 {
        i128::from(self.hour) * 3_600_000_000_000
            + i128::from(self.minute) * 60_000_000_000
            + i128::from(self.second) * 1_000_000_000
            + i128::from(self.ms) * 1_000_000
            + i128::from(self.us) * 1_000
            + i128::from(self.ns)
    }

    /// BalanceTime: los dias enteros que sobran y la hora.
    pub fn from_nanos(ns: i128) -> (i64, Time) {
        let days = ns.div_euclid(NS_PER_DAY) as i64;
        let r = ns.rem_euclid(NS_PER_DAY) as u64;
        let time = Time {
            hour: (r / 3_600_000_000_000) as u8,
            minute: (r / 60_000_000_000 % 60) as u8,
            second: (r / 1_000_000_000 % 60) as u8,
            ms: (r / 1_000_000 % 1000) as u16,
            us: (r / 1_000 % 1000) as u16,
            ns: (r % 1000) as u16,
        };
        (days, time)
    }

    /// Nanosegundos dentro del segundo.
    pub fn subsecond(self) -> u32 {
        u32::from(self.ms) * 1_000_000 + u32::from(self.us) * 1_000 + u32::from(self.ns)
    }

    /// RegulateTime.
    pub fn regulate(v: [f64; 6], reject: bool) -> R<Time> {
        const MAX: [f64; 6] = [23.0, 59.0, 59.0, 999.0, 999.0, 999.0];
        let mut o = [0u16; 6];
        for i in 0..6 {
            let x = v[i];
            if reject && !(0.0..=MAX[i]).contains(&x) {
                return Err(Error::range("invalid time"));
            }
            o[i] = x.clamp(0.0, MAX[i]) as u16;
        }
        Ok(Time { hour: o[0] as u8, minute: o[1] as u8, second: o[2] as u8, ms: o[3], us: o[4], ns: o[5] })
    }
}

impl DateTime {
    pub fn new(date: IsoDate, time: Time) -> DateTime {
        DateTime { date, time }
    }

    /// GetUTCEpochNanoseconds.
    pub fn utc_nanos(self) -> i128 {
        i128::from(self.date.epoch_days()) * NS_PER_DAY + self.time.nanos()
    }

    /// La fecha y hora UTC de unos nanosegundos desde 1970.
    pub fn from_utc_nanos(ns: i128) -> R<DateTime> {
        let (days, time) = Time::from_nanos(ns);
        Ok(DateTime { date: IsoDate::from_days(days)?, time })
    }

    pub fn add_nanos(self, ns: i128) -> R<DateTime> {
        Self::from_utc_nanos(self.utc_nanos().saturating_add(ns))
    }

    /// ISODateTimeWithinLimits.
    pub fn within_limits(self) -> bool {
        let ns = self.utc_nanos();
        ns > -NS_MAX_INSTANT - NS_PER_DAY && ns < NS_MAX_INSTANT + NS_PER_DAY
    }

    pub fn check_limits(self) -> R<DateTime> {
        if self.within_limits() { Ok(self) } else { Err(Error::range("date-time is outside of supported range")) }
    }
}

/// IsValidEpochNanoseconds.
pub fn check_instant(ns: i128) -> R<i128> {
    if (-NS_MAX_INSTANT..=NS_MAX_INSTANT).contains(&ns) { Ok(ns) } else { Err(Error::range("instant is outside of supported range")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_days_round_trip_at_the_edges() {
        for days in [-100_000_001, -100_000_000, -1, 0, 1, 11_016, 100_000_000] {
            let d = IsoDate::from_days(days).unwrap();
            assert_eq!(d.epoch_days(), days);
        }
        assert_eq!(IsoDate::from_days(-100_000_000).unwrap(), IsoDate { year: -271_821, month: 4, day: 20 });
        assert_eq!(IsoDate::from_days(100_000_000).unwrap(), IsoDate { year: 275_760, month: 9, day: 13 });
        assert!(IsoDate::from_days(i64::MAX).is_err());
        assert!(IsoDate::new(i64::MIN, 1, 1).is_err());
    }

    #[test]
    fn iso_weeks() {
        let week = |y, m, d| IsoDate { year: y, month: m, day: d }.week_of_year();
        assert_eq!(week(2021, 1, 1), (53, 2020));
        assert_eq!(week(2024, 12, 30), (1, 2025));
        assert_eq!(week(2026, 12, 31), (53, 2026));
    }
}
