//! Las zonas horarias de Linux: la hora local de la libc y la base de `/usr/share/zoneinfo`.

use super::{CivilTime, MAX_MS, MIN_MS, MS_PER_DAY, TimeOffsets};
use sillar_sys_ffi::linux as libc;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

mod tzif;

/// Ningun archivo de zona llega ni de lejos.
const MAX_ZONE_FILE: u64 = 1 << 20;

/// Segundos al este de UTC en el instante `t` (segundos desde 1970) y si es horario de verano.
fn local(t: i64) -> io::Result<(i64, bool)> {
    libc::tzset();
    // SAFETY: la estructura a cero es valida (su puntero queda nulo) y la libc la rellena.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: entrada y salida validas durante la llamada.
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok((tm.tm_gmtoff, tm.tm_isdst > 0))
}

/// El desplazamiento estandar en `t`, que es de verano: el del momento sin verano mas cercano,
/// mirando mes a mes hasta un ano a cada lado.
fn standard(t: i64, total: i64) -> io::Result<i64> {
    for months in 1..=12 {
        for near in [t - months * 30 * 86_400, t + months * 30 * 86_400] {
            let (offset, dst) = local(near)?;
            if !dst {
                return Ok(offset);
            }
        }
    }
    Ok(total)
}

/// Redondeo al minuto (las horas solares antiguas llevan segundos).
fn minutes(seconds: i64) -> i32 {
    (seconds as f64 / 60.0).round() as i32
}

pub(super) fn offsets_at(unix_ms: i64) -> io::Result<TimeOffsets> {
    let t = unix_ms.clamp(MIN_MS, MAX_MS).div_euclid(1000);
    let (total, dst) = local(t)?;
    let standard = if dst { standard(t, total)? } else { total };
    Ok(TimeOffsets { total_minutes: minutes(total), dst_minutes: minutes(total) - minutes(standard) })
}

/// El instante UTC (segundos) de la hora local `at`, con `offset` el desplazamiento en cada uno.
/// En las horas repetidas vale la primera, y en las que no existen el desplazamiento de antes del
/// cambio (lo que pide ECMAScript).
fn utc_of_local(at: i64, offset: impl Fn(i64) -> io::Result<i64>) -> io::Result<i64> {
    let day = MS_PER_DAY / 1000;
    let (before, after) = (offset(at - day)?, offset(at + day)?);
    for o in [before, after] {
        if offset(at - o)? == o {
            return Ok(at - o);
        }
    }
    Ok(at - before)
}

pub(super) fn offsets_at_local(local_ms: i64) -> io::Result<TimeOffsets> {
    let at = local_ms.clamp(MIN_MS, MAX_MS).div_euclid(1000);
    let utc = utc_of_local(at, |t| local(t).map(|l| l.0))?;
    let mut found = offsets_at(utc * 1000)?;
    // En una hora que no existe, `utc` cae ya pasado el cambio: se da el desplazamiento de antes.
    if local(utc)?.0 != at - utc {
        found = offsets_at((utc - MS_PER_DAY / 1000) * 1000)?;
    }
    Ok(found)
}

pub(super) fn monotonic() -> i64 {
    libc::clock(libc::CLOCK_MONOTONIC).map_or(0, |t| i64::try_from(t.as_nanos() / 100).unwrap_or(i64::MAX))
}

/// La region de la configuracion regional (`es_ES.UTF-8`), con dos letras; vacia si no consta.
fn user_region() -> String {
    let locale = ["LC_ALL", "LC_TIME", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|l| !l.is_empty())).unwrap_or_default();
    let region = locale.split(['.', '@']).next().unwrap_or_default().split_once('_').map_or("", |(_, r)| r);
    if region.len() == 2 && region.bytes().all(|b| b.is_ascii_alphabetic()) { region.to_string() } else { String::new() }
}

pub(super) fn zone_key() -> String {
    let name = Database::open().and_then(|d| d.local_name()).unwrap_or_default();
    format!("{name}|{}|{}", std::env::var("TZ").unwrap_or_default(), user_region())
}

/// La carpeta de la base de zonas.
pub(super) struct Database(PathBuf);

impl Database {
    pub(super) fn open() -> Option<Database> {
        let dir = std::env::var_os("TZDIR").map_or_else(|| PathBuf::from("/usr/share/zoneinfo"), PathBuf::from);
        dir.is_dir().then_some(Database(dir))
    }

    /// La zona de `TZ` o, sin ella, a la que apunta `/etc/localtime` (la que usa la libc).
    pub(super) fn local_name(&self) -> Option<String> {
        let name = match std::env::var("TZ") {
            Ok(tz) => {
                let tz = tz.strip_prefix(':').unwrap_or(&tz);
                // Puesta y vacia es UTC.
                if tz.is_empty() { "Etc/UTC".to_string() } else { self.relative(Path::new(tz)).unwrap_or_else(|| tz.to_string()) }
            }
            Err(_) => std::fs::read_link("/etc/localtime")
                .ok()
                .and_then(|to| to.to_str()?.split_once("zoneinfo/").map(|(_, name)| name.to_string()))
                .or_else(|| std::fs::read_to_string("/etc/timezone").ok().map(|s| s.trim().to_string()))?,
        };
        self.zone(&name).map(|_| name)
    }

    /// El nombre de zona de una ruta dentro de la base.
    fn relative(&self, path: &Path) -> Option<String> {
        path.strip_prefix(&self.0).ok()?.to_str().map(str::to_string)
    }

    /// La zona `name`, si es un nombre de zona (no una ruta que salga de la base ni las variantes
    /// con segundos intercalares) y su archivo lo es de verdad.
    fn zone(&self, name: &str) -> Option<tzif::Zone> {
        let part = |p: &str| !p.is_empty() && !p.starts_with('.') && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"_+-.".contains(&b));
        if name.len() > 64 || !name.split('/').all(part) || name.starts_with("right/") || name.starts_with("posix/") {
            return None;
        }
        let mut data = Vec::new();
        std::fs::File::open(self.0.join(name)).ok()?.take(MAX_ZONE_FILE).read_to_end(&mut data).ok()?;
        tzif::parse(&data)
    }

    pub(super) fn changes(&self, zone: &str, from_ms: i64, to_ms: i64, max: usize) -> Option<Vec<(i64, i32)>> {
        let zone = self.zone(zone)?;
        let (from, to) = (from_ms.clamp(MIN_MS, MAX_MS), to_ms.clamp(MIN_MS, MAX_MS));
        let last_year = CivilTime::from_ms(to).year + 1;
        let mut current = zone.initial;
        let mut out: Vec<(i64, i32)> = Vec::new();
        for (at, offset) in zone.transitions(last_year) {
            let at = at.saturating_mul(1000);
            if at <= from {
                current = offset;
                continue;
            }
            if at >= to {
                break;
            }
            if out.is_empty() {
                out.push((from_ms, current));
            }
            if offset != current && out.len() < max {
                current = offset;
                out.push((at, offset));
            }
        }
        if out.is_empty() {
            out.push((from_ms, current));
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Una zona de mentira de UTC+1 que pasa a UTC+2 en el instante 1 000 000 y vuelve en el
    /// 2 000 000.
    #[test]
    fn local_times_around_a_change() {
        let offset = |t: i64| Ok(if (1_000_000..2_000_000).contains(&t) { 7200 } else { 3600 });
        let utc = |at| utc_of_local(at, offset).unwrap();
        assert_eq!(utc(500_000), 496_400);
        assert_eq!(utc(1_500_000), 1_492_800);
        // La hora que no existe, con el desplazamiento de antes.
        assert_eq!(utc(1_000_000 + 5400), 1_001_800);
        // La repetida, la primera vez.
        assert_eq!(utc(2_000_000 + 5400), 1_998_200);
    }
}
