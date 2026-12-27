//! Las zonas horarias de Windows: sus funciones de hora y la base de su ICU.

use super::{MAX_MS, MIN_MS, TimeOffsets, ZoneDatabase};
use crate::w32::k32::{self, DYNAMIC_TIME_ZONE_INFORMATION, FILETIME, SYSTEMTIME, TIME_ZONE_INFORMATION};
use crate::w32::{check, from_wide};
use std::io;

mod icu;

/// Milisegundos de 1601-01-01 a 1970-01-01.
const EPOCH_1601_MS: i64 = 11_644_473_600_000;

pub(super) fn offsets_at(unix_ms: i64) -> io::Result<TimeOffsets> {
    offsets_with(&Zone::Dynamic(Box::new(current_zone()?)), unix_ms, false)
}

pub(super) fn offsets_at_local(local_ms: i64) -> io::Result<TimeOffsets> {
    offsets_with(&Zone::Dynamic(Box::new(current_zone()?)), local_ms, true)
}

/// `icu.dll` cargada.
pub(super) struct Database(icu::Icu);

impl Database {
    pub(super) fn open() -> Option<Database> {
        icu::Icu::load().map(Database)
    }

    /// Segun la clave de la zona de Windows y la region del usuario. Con el horario de verano
    /// desactivado a mano, la zona fija equivalente (`Etc/GMT-1`), como Chrome.
    pub(super) fn local_name(&self) -> Option<String> {
        let tz = current_zone().ok()?;
        if tz.DynamicDaylightTimeDisabled != 0 {
            let minutes = -(tz.Bias + tz.StandardBias);
            // En `Etc` el signo va al reves: UTC+1 es `Etc/GMT-1`.
            return (minutes % 60 == 0 && minutes != 0).then(|| format!("Etc/GMT{:+}", -minutes / 60));
        }
        self.zone_for_windows(&from_wide(&tz.TimeZoneKeyName), &user_region())
    }

    fn zone_for_windows(&self, windows: &str, region: &str) -> Option<String> {
        icu::zone_for_windows(&self.0, windows, region)
    }

    pub(super) fn changes(&self, zone: &str, from_ms: i64, to_ms: i64, max: usize) -> Option<Vec<(i64, i32)>> {
        icu::zone_changes(&self.0, zone, from_ms, to_ms, max)
    }
}

impl ZoneDatabase {
    /// El nombre IANA de la zona de Windows `windows` (su nombre de clave,
    /// `Romance Standard Time`) para un usuario de `region` (`ES`, o vacia si no se sabe).
    pub fn zone_for_windows(&self, windows: &str, region: &str) -> Option<String> {
        self.0.zone_for_windows(windows, region)
    }
}

/// La region que el usuario tiene puesta en Windows, con dos letras; vacia si no consta.
fn user_region() -> String {
    const GEOCLASS_NATION: u32 = 16;
    const GEO_ISO2: u32 = 4;
    let id = k32::GetUserGeoID(GEOCLASS_NATION);
    let mut buf = [0u16; 8];
    // SAFETY: `buf` es escribible y se dice su tamano.
    let n = unsafe { k32::GetGeoInfoW(id, GEO_ISO2, buf.as_mut_ptr(), buf.len() as i32, 0) };
    if n > 0 { from_wide(&buf) } else { String::new() }
}

pub(super) fn monotonic() -> i64 {
    static FREQUENCY: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    let hz = *FREQUENCY.get_or_init(|| {
        let mut f = 0;
        // SAFETY: `f` es escribible.
        unsafe { k32::QueryPerformanceFrequency(&mut f) };
        f.max(1)
    });
    let mut n = 0;
    // SAFETY: `n` es escribible.
    unsafe { k32::QueryPerformanceCounter(&mut n) };
    i64::try_from(i128::from(n) * 10_000_000 / i128::from(hz)).unwrap_or(i64::MAX)
}

pub(super) fn zone_key() -> String {
    current_zone()
        .map_or_else(|_| String::new(), |z| format!("{}|{}|{}|{}", from_wide(&z.TimeZoneKeyName), z.DynamicDaylightTimeDisabled, z.Bias, user_region()))
}

/// Reglas de una zona: las del sistema, con su historia por anos, o unas fijas.
enum Zone {
    Dynamic(Box<DYNAMIC_TIME_ZONE_INFORMATION>),
    #[cfg_attr(not(test), allow(dead_code))]
    Fixed(TIME_ZONE_INFORMATION),
}

fn current_zone() -> io::Result<DYNAMIC_TIME_ZONE_INFORMATION> {
    // SAFETY: la estructura a cero es valida y el sistema la rellena entera.
    let mut tz: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `tz` es escribible y del tamano esperado.
    let r = unsafe { k32::GetDynamicTimeZoneInformation(&mut tz) };
    if r == k32::TIME_ZONE_ID_INVALID {
        return Err(io::Error::last_os_error());
    }
    Ok(tz)
}

fn to_system_time(ms: i64) -> io::Result<SYSTEMTIME> {
    let t = (ms.clamp(MIN_MS, MAX_MS) + EPOCH_1601_MS) as u64 * 10_000;
    let ft = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    let mut st = SYSTEMTIME::default();
    // SAFETY: punteros a estructuras validas durante la llamada.
    check(unsafe { k32::FileTimeToSystemTime(&ft, &mut st) })?;
    Ok(st)
}

fn system_time_ms(st: &SYSTEMTIME) -> io::Result<i64> {
    let mut ft = FILETIME::default();
    // SAFETY: punteros a estructuras validas durante la llamada.
    check(unsafe { k32::SystemTimeToFileTime(st, &mut ft) })?;
    let t = (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
    Ok((t / 10_000) as i64 - EPOCH_1601_MS)
}

/// Con `local`, `ms` es hora local y se busca su UTC; si no, al reves.
fn offsets_with(zone: &Zone, ms: i64, local: bool) -> io::Result<TimeOffsets> {
    let from = to_system_time(ms)?;
    let mut to = SYSTEMTIME::default();
    // SAFETY: la zona, `from` y `to` son estructuras validas durante la llamada.
    let ok = unsafe {
        match (zone, local) {
            (Zone::Dynamic(tz), true) => k32::TzSpecificLocalTimeToSystemTimeEx(&**tz, &from, &mut to),
            (Zone::Dynamic(tz), false) => k32::SystemTimeToTzSpecificLocalTimeEx(&**tz, &from, &mut to),
            (Zone::Fixed(tz), true) => k32::TzSpecificLocalTimeToSystemTime(tz, &from, &mut to),
            (Zone::Fixed(tz), false) => k32::SystemTimeToTzSpecificLocalTime(tz, &from, &mut to),
        }
    };
    check(ok)?;
    let (from_ms, to_ms) = (system_time_ms(&from)?, system_time_ms(&to)?);
    let diff = if local { from_ms - to_ms } else { to_ms - from_ms };
    let total = (diff as f64 / 60_000.0).round() as i32;
    let local_time = if local { &from } else { &to };
    let standard = match zone {
        Zone::Fixed(tz) => -(tz.Bias + tz.StandardBias),
        Zone::Dynamic(tz) => {
            // Las reglas pueden cambiar de un ano a otro: el horario estandar es el de ese ano.
            // SAFETY: la estructura a cero es valida y el sistema la rellena.
            let mut year: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: punteros validos durante la llamada.
            if unsafe { k32::GetTimeZoneInformationForYear(local_time.wYear, &**tz, &mut year) } != 0 {
                -(year.Bias + year.StandardBias)
            } else {
                -(tz.Bias + tz.StandardBias)
            }
        }
    };
    Ok(TimeOffsets { total_minutes: total, dst_minutes: total - standard })
}

#[cfg(test)]
mod tests {
    use super::super::CivilTime;
    use super::*;

    fn ms(y: i64, m: u8, d: u8, h: u8) -> i64 {
        CivilTime { year: y, month: m, day: d, weekday: 0, hour: h, minute: 0, second: 0, millisecond: 0 }.to_ms()
    }

    /// Zona con reglas fijas como la de Madrid: UTC+1 y UTC+2 en verano, del ultimo
    /// domingo de marzo al ultimo de octubre.
    fn madrid() -> Zone {
        // SAFETY: estructura de datos simples; a cero es valida.
        let mut tz: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
        tz.Bias = -60;
        tz.DaylightBias = -60;
        tz.StandardDate = SYSTEMTIME { wMonth: 10, wDay: 5, wHour: 3, ..SYSTEMTIME::default() };
        tz.DaylightDate = SYSTEMTIME { wMonth: 3, wDay: 5, wHour: 2, ..SYSTEMTIME::default() };
        Zone::Fixed(tz)
    }

    #[test]
    fn daylight_saving_rules() {
        let tz = madrid();
        let winter = offsets_with(&tz, ms(2026, 1, 15, 12), false).unwrap();
        assert_eq!(winter, TimeOffsets { total_minutes: 60, dst_minutes: 0 });
        let summer = offsets_with(&tz, ms(2026, 7, 1, 12), false).unwrap();
        assert_eq!(summer, TimeOffsets { total_minutes: 120, dst_minutes: 60 });
        assert!(summer.is_dst() && summer.standard_minutes() == 60);
        // El cambio de 2026: 29 de marzo a la 01:00 UTC.
        assert_eq!(offsets_with(&tz, ms(2026, 3, 29, 0), false).unwrap().total_minutes, 60);
        assert_eq!(offsets_with(&tz, ms(2026, 3, 29, 1), false).unwrap().total_minutes, 120);
        // Desde la hora local.
        assert_eq!(offsets_with(&tz, ms(2026, 7, 1, 14), true).unwrap().total_minutes, 120);
        assert_eq!(offsets_with(&tz, ms(2026, 12, 1, 14), true).unwrap().total_minutes, 60);
    }
}
