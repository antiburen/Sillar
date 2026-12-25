//! Duraciones: los diez campos que ve el script y su forma interna exacta (fecha en unidades de
//! calendario y tiempo en nanosegundos).

use crate::units::{NS_PER_DAY, Unit};
use crate::{Error, R};

/// maxTimeDuration: 2^53 segundos menos un nanosegundo.
pub const MAX_TIME_DURATION: i128 = (1 << 53) * 1_000_000_000 - 1;

/// Anos, meses, semanas, dias, horas, minutos, segundos, ms, us y ns: enteros guardados como
/// numeros, como pide la norma (los valores enormes ya redondeados).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Duration(pub [f64; 10]);

/// Las partes de calendario de una duracion.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DateDur {
    pub years: i64,
    pub months: i64,
    pub weeks: i64,
    pub days: i64,
}

/// Duracion interna: calendario mas tiempo exacto.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Internal {
    pub date: DateDur,
    pub time: i128,
}

impl DateDur {
    pub fn sign(self) -> i32 {
        [self.years, self.months, self.weeks, self.days].into_iter().find(|v| *v != 0).map_or(0, |v| v.signum() as i32)
    }

    /// CreateDateDurationRecord: valida como duracion.
    pub fn new(years: i64, months: i64, weeks: i64, days: i64) -> R<DateDur> {
        let d = DateDur { years, months, weeks, days };
        Duration([years as f64, months as f64, weeks as f64, days as f64, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]).check()?;
        Ok(d)
    }
}

impl Internal {
    pub fn sign(self) -> i32 {
        match self.date.sign() {
            0 => self.time.signum() as i32,
            s => s,
        }
    }
}

/// AddTimeDuration y Add24HourDaysToTimeDuration, con su limite.
pub fn add_time(a: i128, b: i128) -> R<i128> {
    let r = a.saturating_add(b);
    if r.unsigned_abs() > MAX_TIME_DURATION as u128 {
        return Err(Error::range("duration time is out of range"));
    }
    Ok(r)
}

pub fn add_days_to_time(time: i128, days: i64) -> R<i128> {
    add_time(time, i128::from(days) * NS_PER_DAY)
}

impl Duration {
    pub fn sign(&self) -> i32 {
        self.0.iter().find(|v| **v != 0.0).map_or(0, |v| if *v < 0.0 { -1 } else { 1 })
    }

    /// IsValidDuration, o RangeError.
    pub fn check(&self) -> R<()> {
        let bad = || Error::range("invalid duration");
        let sign = self.sign();
        for (i, v) in self.0.iter().enumerate() {
            // Por encima de 1e30 nada es valido, y asi las cuentas siguientes no desbordan.
            if !v.is_finite() || v.abs() > 1e30 || (*v < 0.0 && sign > 0) || (*v > 0.0 && sign < 0) {
                return Err(bad());
            }
            if i < 3 && v.abs() >= 4_294_967_296.0 {
                return Err(bad());
            }
        }
        if self.total_day_time_nanos().unsigned_abs() > MAX_TIME_DURATION as u128 {
            return Err(bad());
        }
        Ok(())
    }

    /// Un campo como entero exacto.
    pub fn int(&self, i: usize) -> i128 {
        self.0[i] as i128
    }

    /// TimeDurationFromComponents: las horas y menores.
    pub fn time_nanos(&self) -> i128 {
        (4..10).map(|i| self.int(i).saturating_mul(Unit::ALL[i].nanos())).fold(0, i128::saturating_add)
    }

    fn total_day_time_nanos(&self) -> i128 {
        self.int(3).saturating_mul(NS_PER_DAY).saturating_add(self.time_nanos())
    }

    pub fn new(v: [f64; 10]) -> R<Duration> {
        let mut d = Duration(v);
        d.check()?;
        for x in &mut d.0 {
            // Sin ceros negativos.
            *x += 0.0;
        }
        Ok(d)
    }

    pub fn negated(&self) -> Duration {
        Duration(self.0.map(|v| if v == 0.0 { 0.0 } else { -v }))
    }

    pub fn abs(&self) -> Duration {
        Duration(self.0.map(f64::abs))
    }

    /// DefaultTemporalLargestUnit.
    pub fn largest_unit(&self) -> Unit {
        self.0.iter().position(|v| *v != 0.0).map_or(Unit::Nanosecond, |i| Unit::ALL[i])
    }

    pub fn date(&self) -> DateDur {
        DateDur { years: self.int(0) as i64, months: self.int(1) as i64, weeks: self.int(2) as i64, days: self.int(3) as i64 }
    }

    /// ToInternalDurationRecord.
    pub fn internal(&self) -> Internal {
        Internal { date: self.date(), time: self.time_nanos() }
    }

    /// ToInternalDurationRecordWith24HourDays.
    pub fn internal_24h(&self) -> R<Internal> {
        let date = DateDur { days: 0, ..self.date() };
        Ok(Internal { date, time: add_days_to_time(self.time_nanos(), self.date().days)? })
    }

    /// ToDateDurationRecordWithoutTime.
    pub fn date_without_time(&self) -> R<DateDur> {
        let i = self.internal_24h()?;
        Ok(DateDur { days: (i.time / NS_PER_DAY) as i64, ..i.date })
    }

    /// TemporalDurationFromInternal: reparte el tiempo desde `largest`.
    pub fn from_internal(internal: Internal, largest: Unit) -> R<Duration> {
        let sign = internal.time.signum();
        let ns = internal.time.abs();
        let top = (largest as usize).max(Unit::Day as usize);
        // De dias a nanosegundos: cada unidad se queda lo que no cabe en las mayores.
        let mut out = [0i128; 7];
        let mut rest = ns;
        for i in top..10 {
            let size = Unit::ALL[i].nanos();
            out[i - 3] = rest / size;
            rest %= size;
        }
        let d = internal.date;
        let f = |v: i128| v as f64;
        Duration::new([
            d.years as f64,
            d.months as f64,
            d.weeks as f64,
            f(i128::from(d.days) + out[0] * sign),
            f(out[1] * sign),
            f(out[2] * sign),
            f(out[3] * sign),
            f(out[4] * sign),
            f(out[5] * sign),
            f(out[6] * sign),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_those_of_the_specification() {
        let mut v = [0.0; 10];
        v[6] = 9_007_199_254_740_991.0;
        assert!(Duration::new(v).is_ok());
        v[6] = 9_007_199_254_740_992.0;
        assert!(Duration::new(v).is_err());
        v[6] = 0.0;
        v[0] = 4_294_967_296.0;
        assert!(Duration::new(v).is_err());
        v[0] = 1e300;
        assert!(Duration::new(v).is_err());
    }

    #[test]
    fn balancing_keeps_the_sign() {
        let d = Duration::from_internal(Internal { time: -90_061_000_000_001, ..Internal::default() }, Unit::Day).unwrap();
        assert_eq!(d.0, [0.0, 0.0, 0.0, -1.0, -1.0, -1.0, -1.0, 0.0, 0.0, -1.0]);
        let h = Duration::from_internal(Internal { time: 90_000_000_000_000, ..Internal::default() }, Unit::Hour).unwrap();
        assert_eq!(h.0[4], 25.0);
    }
}
