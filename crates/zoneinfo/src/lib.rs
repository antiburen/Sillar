//! La hora civil y la base de zonas horarias de los sistemas que la guardan en archivos TZif: [`parse`] lee
//! un archivo y [`posix`] una regla `TZ`; [`build`] junta la carpeta del sistema en un bloque que [`Image`]
//! lee desde un proceso que no puede abrirla. Sin llamadas propias al sistema.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

#[cfg(unix)]
mod image;
mod tzif;

#[cfg(unix)]
pub use image::{Image, MAX_ZONE_FILE, build, read_bounded, valid_name};
pub use tzif::{Zone, parse, posix, utc};

pub const MS_PER_DAY: i64 = 86_400_000;

/// Fecha y hora civil, sin zona.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CivilTime {
    pub year: i64,
    /// 1 a 12.
    pub month: u8,
    /// 1 a 31.
    pub day: u8,
    /// 0 domingo a 6 sabado.
    pub weekday: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub millisecond: u16,
}

impl CivilTime {
    /// Fecha y hora de `ms` milisegundos desde 1970-01-01T00:00:00 (en la misma escala).
    pub fn from_ms(ms: i64) -> CivilTime {
        let days = ms.div_euclid(MS_PER_DAY);
        let rest = ms.rem_euclid(MS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        CivilTime {
            year,
            month,
            day,
            weekday: (days + 4).rem_euclid(7) as u8,
            hour: (rest / 3_600_000) as u8,
            minute: (rest / 60_000 % 60) as u8,
            second: (rest / 1000 % 60) as u8,
            millisecond: (rest % 1000) as u16,
        }
    }

    /// Inversa de [`CivilTime::from_ms`] (el dia de la semana no se usa).
    pub fn to_ms(&self) -> i64 {
        let days = days_from_civil(self.year, self.month, self.day);
        days * MS_PER_DAY + i64::from(self.hour) * 3_600_000 + i64::from(self.minute) * 60_000 + i64::from(self.second) * 1000 + i64::from(self.millisecond)
    }
}

/// Dias desde 1970-01-01 de una fecha del calendario gregoriano proleptico.
pub fn days_from_civil(y: i64, m: u8, d: u8) -> i64 {
    let (m, d) = (i64::from(m.clamp(1, 12)), i64::from(d));
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u8, u8) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1601, 1, 1), -134_774);
        assert_eq!(days_from_civil(30827, 12, 31), 10_540_167);
        assert_eq!(days_from_civil(9999, 12, 30), 2_932_895);
        for t in [0, 951_782_400_000, -1, -86_400_001, 1_700_000_000_123, -62_135_596_800_000, 8_640_000_000_000_000] {
            assert_eq!(CivilTime::from_ms(t).to_ms(), t, "{t}");
        }
        let c = CivilTime::from_ms(951_782_400_000 + 3_723_004);
        assert_eq!((c.year, c.month, c.day, c.weekday), (2000, 2, 29, 2));
        assert_eq!((c.hour, c.minute, c.second, c.millisecond), (1, 2, 3, 4));
        assert_eq!(CivilTime::from_ms(-1).year, 1969);
    }
}
