//! Hora local con las reglas de zona horaria del sistema, horario de verano incluido.
//!
//! Los instantes se dan en milisegundos desde 1970-01-01T00:00:00Z, como en `Date` de
//! JavaScript. Las reglas se consultan para los anos 1601 a 9999 (lo que admiten bien las
//! funciones de Windows); fuera de ese rango se usan las del extremo mas cercano.

use std::io;

pub use sillar_zoneinfo::CivilTime;
use sillar_zoneinfo::MS_PER_DAY;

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

/// 1601-01-03 y 9999-12-30: un margen de dias para que la hora local tambien quepa.
const MIN_MS: i64 = -134_772 * MS_PER_DAY;
const MAX_MS: i64 = 2_932_895 * MS_PER_DAY;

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
