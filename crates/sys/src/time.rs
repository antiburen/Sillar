//! Hora local con las reglas de zona horaria del sistema, horario de verano incluido.
//!
//! Los instantes se dan en milisegundos desde 1970-01-01T00:00:00Z, como en `Date` de
//! JavaScript. Las reglas se consultan para los anos 1601 a 9999 (lo que admiten bien las
//! funciones de Windows); fuera de ese rango se usan las del extremo mas cercano.

use std::io;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(target_os = "linux")]
pub(crate) use linux::for_child;

const MS_PER_DAY: i64 = 86_400_000;
/// 1601-01-03 y 9999-12-30: un margen de dias para que la hora local tambien quepa.
const MIN_MS: i64 = -134_772 * MS_PER_DAY;
const MAX_MS: i64 = 2_932_895 * MS_PER_DAY;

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

/// Desplazamientos de la hora local respecto a UTC en un instante.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeOffsets {
    /// Minutos que se suman a UTC para obtener la hora local, horario de verano incluido.
    pub total_minutes: i32,
    /// Parte del total debida al horario de verano; 0 en horario estandar.
    pub dst_minutes: i32,
}

impl TimeOffsets {
    /// Desplazamiento del horario estandar de la zona en ese ano.
    pub fn standard_minutes(&self) -> i32 {
        self.total_minutes - self.dst_minutes
    }

    pub fn is_dst(&self) -> bool {
        self.dst_minutes != 0
    }
}

/// Hora local de un instante y los desplazamientos aplicados.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub time: CivilTime,
    pub offsets: TimeOffsets,
}

/// Hora local de un instante UTC segun la zona horaria actual del sistema.
pub fn utc_to_local(unix_ms: i64) -> io::Result<LocalTime> {
    let offsets = offsets_at(unix_ms)?;
    let local = unix_ms.saturating_add(i64::from(offsets.total_minutes) * 60_000);
    Ok(LocalTime { time: CivilTime::from_ms(local), offsets })
}

/// Desplazamientos de la zona horaria actual en el instante UTC `unix_ms`.
pub fn offsets_at(unix_ms: i64) -> io::Result<TimeOffsets> {
    os::offsets_at(unix_ms)
}

/// Desplazamientos que corresponden a una hora local, dada como milisegundos desde
/// 1970-01-01T00:00:00 en hora local (para construir fechas a partir de sus campos). En
/// las horas repetidas o inexistentes por el cambio de hora decide el sistema.
pub fn offsets_at_local(local_ms: i64) -> io::Result<TimeOffsets> {
    os::offsets_at_local(local_ms)
}

/// La base de zonas horarias del sistema (en Windows, la de su ICU, desde Windows 10 1903).
/// Mientras vive esta abierta; al soltarla se descarga.
pub struct ZoneDatabase(os::Database);

impl ZoneDatabase {
    /// `None` si el sistema no la trae.
    pub fn open() -> Option<ZoneDatabase> {
        os::Database::open().map(ZoneDatabase)
    }

    /// El nombre IANA de la zona horaria actual (`Europe/Madrid`). `None` si el sistema no sabe
    /// decirlo.
    pub fn local_name(&self) -> Option<String> {
        self.0.local_name()
    }

    /// Los cambios de desplazamiento de la zona IANA `zone`, con su historia, entre `from_ms` y
    /// `to_ms` (UTC, ms desde 1970): (desde cuando, segundos al este de UTC), a lo sumo `max` y
    /// el primero en `from_ms`. `None` si el nombre no es el de una zona de la base.
    pub fn changes(&self, zone: &str, from_ms: i64, to_ms: i64, max: usize) -> Option<Vec<(i64, i32)>> {
        self.0.changes(zone, from_ms, to_ms, max)
    }
}

/// Tiempo monotono del equipo, en unidades de 100 ns: el mismo para todos los procesos, para
/// comparar instantes entre ellos (`Instant` no sale del suyo).
pub fn monotonic() -> i64 {
    os::monotonic()
}

/// Lo que distingue la zona y la region puestas ahora en el sistema: es otro si cambian ellas.
pub fn zone_key() -> String {
    os::zone_key()
}

/// Dias desde 1970-01-01 de una fecha del calendario gregoriano proleptico.
fn days_from_civil(y: i64, m: u8, d: u8) -> i64 {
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
    fn the_monotonic_time_counts_like_an_instant() {
        let (a, start) = (monotonic(), std::time::Instant::now());
        std::thread::sleep(std::time::Duration::from_millis(5));
        let inside = start.elapsed().as_nanos() as i64 / 100;
        let all = monotonic() - a;
        assert!(a > 0 && all >= inside - 1, "{all} frente a {inside}");
    }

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

    #[test]
    fn current_zone_is_consistent() {
        let now = 1_765_000_000_000;
        let o = offsets_at(now).unwrap();
        assert!(o.total_minutes.abs() <= 14 * 60, "{o:?}");
        let l = utc_to_local(now).unwrap();
        assert_eq!(l.offsets, o);
        assert_eq!(l.time.to_ms(), now + i64::from(o.total_minutes) * 60_000);
        assert_eq!(offsets_at_local(l.time.to_ms()).unwrap().total_minutes, o.total_minutes);
        // Fuera del rango de Windows se usan los extremos, sin fallar.
        assert!(offsets_at(-8_640_000_000_000_000).is_ok());
        assert!(offsets_at(8_640_000_000_000_000).is_ok());
        assert_eq!(utc_to_local(8_640_000_000_000_000).unwrap().time.year, 275_760);
    }
}
