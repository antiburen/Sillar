//! Sistema en Linux: `/proc`, las variables del entorno y las carpetas de XDG.

use super::{MAX_LANGUAGES, MemoryStatus};
use sillar_sys_ffi::linux as libc;
use std::ffi::{CString, OsString};
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(super) use sillar_sys_ffi::linux::random_u64;

fn unsupported(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, format!("{what}: no disponible en Linux"))
}

pub(super) fn memory_status() -> io::Result<MemoryStatus> {
    let info = std::fs::read_to_string("/proc/meminfo")?;
    let field = |key: &str| {
        info.lines()
            .find_map(|l| l.strip_prefix(key)?.split_whitespace().next()?.parse::<u64>().ok())
            .map(|k| k.saturating_mul(1024))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("sin {key}")))
    };
    let (total, available) = (field("MemTotal:")?, field("MemAvailable:")?);
    let used = total.saturating_sub(available);
    let load_percent = (u128::from(used) * 100 / u128::from(total.max(1))) as u32;
    Ok(MemoryStatus { total_physical: total, available_physical: available, load_percent })
}

pub(super) fn disk_space(dir: &Path) -> io::Result<(u64, u64)> {
    let path = CString::new(dir.as_os_str().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut s = libc::statvfs::default();
    // SAFETY: `path` termina en NUL y `s` es escribible y del tamano que espera la libc.
    libc::check(unsafe { libc::get_statvfs(path.as_ptr(), &mut s) })?;
    Ok((s.f_bavail.saturating_mul(s.f_frsize), s.f_blocks.saturating_mul(s.f_frsize)))
}

/// Aqui todo archivo es disperso sin marcarlo; FAT y exFAT no lo admiten.
pub(super) fn set_sparse(file: &File) -> io::Result<()> {
    const MSDOS: i64 = 0x4d44;
    const EXFAT: i64 = 0x2011_bab0;
    let mut s = libc::statfs::default();
    // SAFETY: descriptor de `file`, abierto; `s` es escribible y del tamano que escribe el nucleo.
    libc::check(unsafe { libc::get_fstatfs(file.as_raw_fd(), &mut s) })?;
    if s.f_type == MSDOS || s.f_type == EXFAT { Err(unsupported("archivos dispersos en este volumen")) } else { Ok(()) }
}

pub(super) fn windows_version() -> Option<(u32, u32, u32)> {
    None
}

/// Todavia no hay aviso de memoria baja: no se puede crear ninguno.
#[derive(Debug)]
pub(super) enum LowMemoryMonitor {}

impl LowMemoryMonitor {
    pub(super) fn new() -> io::Result<LowMemoryMonitor> {
        Err(unsupported("el aviso de memoria baja"))
    }

    pub(super) fn is_low(&self) -> io::Result<bool> {
        match *self {}
    }

    pub(super) fn wait(&self, _timeout: Option<Duration>) -> io::Result<bool> {
        match *self {}
    }
}

pub(super) fn system_directory() -> io::Result<PathBuf> {
    Err(unsupported("la carpeta de programas del sistema"))
}

/// Aun no se distinguen las unidades: se contesta que no, que es lo que no da acceso a nada.
pub(super) fn on_fixed_drive(_path: &Path) -> bool {
    false
}

/// Una variable del entorno con una ruta absoluta; XDG manda ignorar las relativas.
fn absolute(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

fn home() -> io::Result<PathBuf> {
    absolute("HOME").ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "sin carpeta del usuario (HOME)"))
}

/// `$XDG_DATA_HOME` o `~/.local/share`, creada solo para el usuario si faltaba.
pub(super) fn local_data_dir() -> io::Result<PathBuf> {
    let dir = match absolute("XDG_DATA_HOME") {
        Some(d) => d,
        None => home()?.join(".local/share"),
    };
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    Ok(dir)
}

pub(super) fn user_folders() -> Vec<PathBuf> {
    let Ok(home) = home() else { return Vec::new() };
    let config = absolute("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
    let text = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    user_dirs(&text, &home)
}

/// Escritorio, documentos y descargas segun `user-dirs.dirs` (`XDG_X_DIR="$HOME/..."`). Una
/// carpeta puesta en la propia del usuario esta desactivada.
fn user_dirs(text: &str, home: &Path) -> Vec<PathBuf> {
    ["XDG_DESKTOP_DIR=", "XDG_DOCUMENTS_DIR=", "XDG_DOWNLOAD_DIR="]
        .iter()
        .filter_map(|key| {
            let value = text.lines().rev().find_map(|l| l.trim().strip_prefix(key))?.strip_prefix('"')?.strip_suffix('"')?;
            let dir = match value.strip_prefix("$HOME") {
                Some(rest) => home.join(rest.trim_start_matches('/')),
                None => PathBuf::from(value),
            };
            (dir.is_absolute() && dir != home).then_some(dir)
        })
        .collect()
}

/// Un archivo con cerrojo en la carpeta de ejecucion del usuario (o en la de sus datos). El
/// cerrojo se suelta al cerrarlo, tambien si el proceso muere.
#[derive(Debug)]
pub(super) struct Instance {
    _file: File,
}

pub(super) fn acquire(app_id: &str) -> io::Result<Option<Instance>> {
    let dir = match absolute("XDG_RUNTIME_DIR") {
        Some(d) => d,
        None => local_data_dir()?,
    };
    let mut o = std::fs::OpenOptions::new();
    let file = o.write(true).create(true).truncate(false).mode(0o600).open(dir.join(format!("{app_id}.single-instance")))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Instance { _file: file })),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

/// `rename` sustituye de una vez; volcar la carpeta lo deja en disco.
pub(super) fn rename_over(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)?;
    let dir = to.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    File::open(dir)?.sync_all()
}

/// Falta conservar el dueno, las listas de acceso y los atributos extendidos.
pub(super) fn replace_file(_from: &Path, _to: &Path) -> io::Result<()> {
    Err(unsupported("sustituir un archivo conservando sus permisos"))
}

/// Los idiomas del entorno (`LANGUAGE` y la configuracion regional de los mensajes).
pub(super) fn preferred_languages() -> io::Result<Vec<String>> {
    let var = |name: &str| std::env::var_os(name).and_then(|v: OsString| v.into_string().ok()).filter(|v| !v.is_empty());
    let locale = var("LC_ALL").or_else(|| var("LC_MESSAGES")).or_else(|| var("LANG"));
    let found = languages(var("LANGUAGE").as_deref(), locale.as_deref());
    if found.is_empty() { Err(io::Error::new(io::ErrorKind::NotFound, "el entorno no dice ningun idioma")) } else { Ok(found) }
}

/// Como gettext: con la configuracion `C` no hay idioma; si no, `LANGUAGE` (una lista) va
/// delante de ella.
fn languages(list: Option<&str>, locale: Option<&str>) -> Vec<String> {
    let Some(tag) = locale.and_then(bcp47) else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    for t in list.unwrap_or_default().split(':').filter_map(bcp47).chain([tag]) {
        if !out.contains(&t) && out.len() < MAX_LANGUAGES {
            out.push(t);
        }
    }
    out
}

/// `es_ES.UTF-8@euro` es `es-ES`; `C`, `POSIX` y lo que no sea una etiqueta, nada.
fn bcp47(locale: &str) -> Option<String> {
    let name = locale.split(['.', '@']).next().unwrap_or_default();
    let mut parts = name.split('_');
    let language = parts.next().filter(|l| (2..=8).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphabetic()) && *l != "POSIX")?;
    let region = parts.next().filter(|r| (2..=3).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_alphanumeric()));
    Some(match region {
        Some(r) => format!("{language}-{r}"),
        None => language.to_string(),
    })
}

/// Todavia no se le pregunta al escritorio: el claro, como cuando no se puede saber.
pub(super) fn prefers_dark_theme() -> bool {
    false
}

pub(super) fn open_external(_url: &str) -> io::Result<()> {
    Err(unsupported("abrir un enlace en otra aplicacion"))
}

#[cfg(test)]
mod tests {
    use super::super::{LowMemoryMonitor, disk_space, memory_status, replace_file, set_sparse};
    use super::*;

    #[test]
    fn what_is_missing_says_so() {
        assert_eq!(LowMemoryMonitor::new().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(replace_file(Path::new("a"), Path::new("b")).unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(open_external("mailto:a@b.c").unwrap_err().kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    fn memory_disk_and_sparse_files() {
        let m = memory_status().unwrap();
        assert!(m.total_physical > 0 && m.available_physical <= m.total_physical && m.load_percent <= 100);
        let dir = std::env::temp_dir();
        let (free, total) = disk_space(&dir).unwrap();
        assert!(total > 0 && free <= total);
        assert!(disk_space(Path::new("/no/existe")).is_err());
        let path = dir.join(format!("sillar-sys-sparse-{}", random_u64().unwrap()));
        set_sparse(&File::create(&path).unwrap()).unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn languages_from_the_environment() {
        assert_eq!(languages(None, Some("es_ES.UTF-8@euro")), ["es-ES"]);
        assert_eq!(languages(Some("ca:es_ES:en"), Some("es_ES.UTF-8")), ["ca", "es-ES", "en"]);
        for none in ["C", "C.UTF-8", "POSIX", "", "../x"] {
            assert!(languages(Some("es"), Some(none)).is_empty(), "{none}");
        }
        assert!(languages(Some("es"), None).is_empty());
        if let Ok(found) = preferred_languages() {
            assert!(found.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')), "{found:?}");
        }
    }

    #[test]
    fn the_folders_of_the_user() {
        let text = "# x\nXDG_DESKTOP_DIR=\"$HOME/Escritorio\"\nXDG_DOCUMENTS_DIR=\"$HOME/\"\nXDG_DOWNLOAD_DIR=\"/d/bajadas\"\n";
        assert_eq!(user_dirs(text, Path::new("/casa/u")), [Path::new("/casa/u/Escritorio"), Path::new("/d/bajadas")]);
        assert!(user_dirs("XDG_DESKTOP_DIR=relativa\n", Path::new("/casa/u")).is_empty());
    }
}
