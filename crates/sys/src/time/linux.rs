//! Las zonas horarias de Linux: la hora local de la libc y la base de `/usr/share/zoneinfo`. Un
//! proceso aislado no puede abrirlas: usa la base que le monta quien lo lanza ([`for_child`]).

use super::{CivilTime, MAX_MS, MIN_MS, MS_PER_DAY, TimeOffsets};
use sillar_sys_ffi::linux as libc;
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

mod image;
mod tzif;

use image::{Image, valid_name};

const ZONE_FOLDER: &str = "/usr/share/zoneinfo";
const LOCALTIME: &str = "/etc/localtime";

/// Lo que un proceso aislado sabe de las zonas.
struct Inherited {
    /// `None`: la base heredada no se puede leer.
    image: Option<Image>,
    /// La zona del equipo; `None` si no se puede leer.
    local: Option<tzif::Zone>,
}

/// `None` si este proceso no esta aislado.
fn inherited() -> Option<&'static Inherited> {
    static INHERITED: OnceLock<Option<Inherited>> = OnceLock::new();
    INHERITED
        .get_or_init(|| {
            sillar_sys_jail::status().sealed.as_ref()?;
            // SAFETY: descriptor que dejo puesto quien lanzo este proceso y que nadie mas usa.
            let file = unsafe { File::from_raw_fd(sillar_sys_jail::ZONES_FD as i32) };
            // SAFETY: descriptor vivo; `F_GET_SEALS` no lee mas argumentos.
            let seals = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GET_SEALS) };
            let frozen = seals != -1 && seals & (libc::F_SEAL_WRITE | libc::F_SEAL_SHRINK) == libc::F_SEAL_WRITE | libc::F_SEAL_SHRINK;
            // Queda abierto en lo que se guarda, que no se suelta.
            let image = frozen.then_some(file).and_then(Image::open);
            let local = image.as_ref().and_then(|i| local_zone(i, std::env::var("TZ").ok()));
            Some(Inherited { image, local })
        })
        .as_ref()
}

/// La zona del equipo segun `tz` (la variable `TZ`), como la elige glibc.
fn local_zone(image: &Image, tz: Option<String>) -> Option<tzif::Zone> {
    let Some(tz) = tz else {
        return if image.has("") { tzif::parse(&image.read("")?) } else { Some(tzif::utc()) };
    };
    let tz = tz.strip_prefix(':').unwrap_or(&tz);
    if valid_name(tz) && image.has(tz) {
        return tzif::parse(&image.read(tz)?);
    }
    tzif::posix(tz).unwrap_or_else(|| Some(tzif::utc()))
}

/// Segundos al este de UTC en el instante `t` (segundos desde 1970) y si es horario de verano.
fn local(t: i64) -> io::Result<(i64, bool)> {
    if let Some(inherited) = inherited() {
        let zone =
            inherited.local.as_ref().ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "la zona del equipo no se puede leer dentro del aislamiento"))?;
        let (offset, summer) = zone.at(t);
        return Ok((offset.into(), summer));
    }
    system_local(t)
}

/// Lo que dice la libc.
fn system_local(t: i64) -> io::Result<(i64, bool)> {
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

/// La base de zonas: la carpeta del sistema o la heredada.
pub(super) enum Database {
    Folder(PathBuf),
    Inherited(&'static Image),
}

fn zone_folder() -> PathBuf {
    std::env::var_os("TZDIR").map_or_else(|| PathBuf::from(ZONE_FOLDER), PathBuf::from)
}

impl Database {
    pub(super) fn open() -> Option<Database> {
        if let Some(inherited) = inherited() {
            return inherited.image.as_ref().map(Database::Inherited);
        }
        let dir = zone_folder();
        dir.is_dir().then_some(Database::Folder(dir))
    }

    /// La zona de `TZ` o, sin ella, a la que apunta `/etc/localtime` (la que usa la libc).
    pub(super) fn local_name(&self) -> Option<String> {
        let name = match std::env::var("TZ") {
            Ok(tz) => {
                let tz = tz.strip_prefix(':').unwrap_or(&tz);
                // Puesta y vacia es UTC.
                if tz.is_empty() { "Etc/UTC".to_string() } else { self.relative(Path::new(tz)).unwrap_or_else(|| tz.to_string()) }
            }
            Err(_) => match self {
                Database::Inherited(image) => Some(image.local_name.clone()).filter(|n| !n.is_empty())?,
                Database::Folder(_) => std::fs::read_link(LOCALTIME)
                    .ok()
                    .and_then(|to| to.to_str()?.split_once("zoneinfo/").map(|(_, name)| name.to_string()))
                    .or_else(|| std::fs::read_to_string("/etc/timezone").ok().map(|s| s.trim().to_string()))?,
            },
        };
        self.zone(&name).map(|_| name)
    }

    /// El nombre de zona de una ruta dentro de la base.
    fn relative(&self, path: &Path) -> Option<String> {
        let Database::Folder(dir) = self else { return None };
        path.strip_prefix(dir).ok()?.to_str().map(str::to_string)
    }

    /// La zona `name`, si es un nombre de zona y su archivo lo es de verdad.
    fn zone(&self, name: &str) -> Option<tzif::Zone> {
        if !valid_name(name) || name.is_empty() {
            return None;
        }
        tzif::parse(&match self {
            Database::Folder(dir) => image::read_bounded(&dir.join(name))?,
            Database::Inherited(image) => image.read(name)?,
        })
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

/// El `TZ` que se le pone a un hijo para que su hora sea la de `tz` (la variable de este proceso) y
/// el archivo del que sale esa hora. Sin valor, el hijo usa ese archivo.
fn child_zone(database: Option<&Database>, tz: Option<&str>, localtime: &Path) -> (Option<String>, PathBuf) {
    let folder = match database {
        Some(Database::Folder(dir)) => dir.clone(),
        _ => PathBuf::from(ZONE_FOLDER),
    };
    let Some(tz) = tz else {
        // Con nombre, si es exactamente el mismo archivo: asi sigue los cambios de zona.
        let name = database.and_then(Database::local_name);
        let same = |name: &String| image::read_bounded(&folder.join(name)).is_some_and(|z| image::read_bounded(localtime) == Some(z));
        return (name.filter(same), localtime.to_path_buf());
    };
    let plain = tz.strip_prefix(':').unwrap_or(tz);
    let path = Path::new(plain);
    if path.is_absolute() {
        let inside = path.strip_prefix(&folder).ok().and_then(Path::to_str).filter(|n| valid_name(n) && path.is_file());
        return (inside.map(str::to_string), path.to_path_buf());
    }
    // Un nombre, una regla o vacia: tal cual.
    (Some(tz.to_string()), if plain.is_empty() { localtime.to_path_buf() } else { folder.join(plain) })
}

/// La base de zonas para un proceso que se va a aislar (se monta una vez; cada uno recibe su
/// propia apertura, de solo lectura) y el `TZ` que le toca.
pub(crate) fn for_child() -> io::Result<(OwnedFd, Option<OsString>)> {
    static IMAGE: OnceLock<File> = OnceLock::new();
    let tz = std::env::var("TZ").ok();
    let folder = zone_folder();
    let database = Database::Folder(folder.clone());
    let (child_tz, local) = child_zone(Some(&database), tz.as_deref(), Path::new(LOCALTIME));
    let image = match IMAGE.get() {
        Some(image) => image,
        None => {
            // Vacia (UTC) es UTC; si no, el archivo del que sale la hora aqui.
            let local = if tz.as_deref().is_some_and(|t| t.trim_start_matches(':').is_empty()) { None } else { image::read_bounded(&local) };
            let block = image::build(&folder, local.as_deref(), &database.local_name().unwrap_or_default());
            let sealed = crate::ipc::frozen_copy(&block[..], block.len())?;
            IMAGE.get_or_init(|| sealed)
        }
    };
    Ok((crate::ipc::reopen(image)?.into(), child_tz.map(OsString::from)))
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

    /// Todas las zonas del sistema y varias reglas de `TZ`, leidas de lo que hereda un hijo, dan lo
    /// mismo que la libc en cada cambio y entre medias, de 1800 a 2200. En un proceso aparte: cambia
    /// `TZ`.
    #[test]
    fn every_zone_reads_like_the_c_library() {
        const ALONE: &str = "SILLAR_TEST_ZONES_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let test = std::thread::current().name().unwrap().to_string();
            #[allow(clippy::disallowed_methods)] // en pruebas no hay renderers en creacion
            let run = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &test, "--test-threads=1", "--nocapture"])
                .env(ALONE, "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&run.stdout);
            assert!(run.status.success() && said.contains("test result: ok. 1 passed"), "{said}{}", String::from_utf8_lossy(&run.stderr));
            return;
        }
        let block = image::build(Path::new(ZONE_FOLDER), None, "");
        let image = Image::open(crate::ipc::frozen_copy(&block[..], block.len()).unwrap()).expect("el bloque se abre");
        let zones: Vec<String> = image.names().map(str::to_string).collect();
        assert!(zones.len() > 300, "{}", zones.len());
        let rules = [
            "",
            ":Europe/Madrid",
            "CET-1CEST,M3.5.0,M10.5.0/3",
            "AEST-10AEDT,M10.1.0,M4.1.0/3",
            "IST-1GMT0,M10.5.0,M3.5.0/1",
            "<+0545>-5:45",
            "XYZ3",
            "<-03>3<-02>,J60/0,300/0",
            "Ninguna/Zona",
        ];
        let at = |year: i64| super::super::days_from_civil(year, 1, 1) * 86_400;
        let mut compared = 0u64;
        for tz in zones.iter().map(String::as_str).chain(rules) {
            // SAFETY: este proceso solo corre esta prueba: nadie lee el entorno a la vez.
            unsafe { std::env::set_var("TZ", tz) };
            let zone = local_zone(&image, Some(tz.to_string())).unwrap_or_else(|| panic!("{tz}"));
            let changes = zone.transitions(2200).map(|c| c.0).filter(|&c| c > at(1800) && c < at(2200));
            let instants = changes.flat_map(|c| [c - 1, c]).chain((at(1800)..at(2200)).step_by(29 * 86_400 + 3_601));
            for t in instants {
                let (offset, summer) = zone.at(t);
                assert_eq!(system_local(t).unwrap(), (i64::from(offset), summer), "{tz} en {t}");
                compared += 1;
            }
        }
        // Verano sin reglas: un error, no una hora inventada.
        assert!(local_zone(&image, Some("XXX3YYY".into())).is_none());
        println!("{} zonas, {compared} instantes", zones.len());
    }

    /// El `TZ` del hijo y el archivo de la hora, segun lo que tenga puesto este proceso.
    #[test]
    fn what_a_child_is_told_about_the_zone() {
        let folder = Database::Folder(PathBuf::from(ZONE_FOLDER));
        let localtime = Path::new("/usr/share/zoneinfo/Asia/Tokyo");
        let told = |tz| child_zone(Some(&folder), tz, localtime);
        let zone = |name: &str| Path::new(ZONE_FOLDER).join(name);
        for name in ["Europe/Madrid", ":Europe/Madrid", "CET-1CEST,M3.5.0,M10.5.0/3"] {
            assert_eq!(told(Some(name)).0.as_deref(), Some(name));
        }
        assert_eq!(told(Some("")), (Some(String::new()), localtime.to_path_buf()));
        assert_eq!(told(Some(":/usr/share/zoneinfo/Europe/Paris")), (Some("Europe/Paris".into()), zone("Europe/Paris")));
        assert_eq!(told(Some("/etc/localtime")), (None, "/etc/localtime".into()));
    }
}
