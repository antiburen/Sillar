//! Sistema en Linux: `/proc`, las variables del entorno y las carpetas de XDG.

use super::{MAX_LANGUAGES, MemoryStatus};
use sillar_sys_ffi::linux as libc;
use std::ffi::{CStr, CString, OsString};
use std::fs::{File, OpenOptions, Permissions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(super) use sillar_sys_ffi::linux::random_u64;

fn unsupported(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, format!("{what}: no disponible en Linux"))
}

pub(super) fn memory_status() -> io::Result<MemoryStatus> {
    // Un proceso aislado ya no abre archivos: lo tiene abierto desde antes.
    let info = sillar_sys_jail::read_meminfo().unwrap_or_else(|| std::fs::read_to_string("/proc/meminfo"))?;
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

/// No hay sesiones de escritorio remoto de Windows.
pub fn session_disconnected() -> bool {
    false
}

/// Un permiso de escritura (`F_SETLEASE`, `fcntl(2)`) solo se concede si nadie mas tiene abierto el
/// archivo, tampoco este proceso; se suelta al cerrarlo. Si otro lo abre mientras, el nucleo avisa
/// con SIGURG, que sin manejador no hace nada (la de por defecto, SIGIO, terminaria el proceso).
pub(super) fn someone_has_open(file: &Path) -> io::Result<bool> {
    let file = File::open(file)?;
    let fcntl = |command: std::ffi::c_int, value: std::ffi::c_int| {
        // SAFETY: descriptor de `file`, abierto; las dos ordenes llevan un entero y no tocan memoria.
        libc::check(unsafe { libc::fcntl(file.as_raw_fd(), command, value) })
    };
    fcntl(libc::F_SETSIG, libc::SIGURG)?;
    match fcntl(libc::F_SETLEASE, libc::F_WRLCK) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(true),
        Err(e) => Err(e),
    }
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
    create_private_dir_all(&dir)?;
    Ok(dir)
}

pub(super) fn user_folders() -> Vec<PathBuf> {
    let Ok(home) = home() else { return Vec::new() };
    user_dirs(&user_dirs_file(&home), &home)
}

pub(super) fn download_dir() -> Option<PathBuf> {
    let home = home().ok()?;
    Some(download_dir_in(&user_dirs_file(&home), &home))
}

fn user_dirs_file(home: &Path) -> String {
    let config = absolute("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
    std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default()
}

/// Escritorio, documentos y descargas segun `user-dirs.dirs` (`XDG_X_DIR="$HOME/..."`). Una
/// carpeta puesta en la propia del usuario esta desactivada.
fn user_dirs(text: &str, home: &Path) -> Vec<PathBuf> {
    ["XDG_DESKTOP_DIR=", "XDG_DOCUMENTS_DIR=", DOWNLOAD_KEY].iter().filter_map(|key| user_dir(text, home, key)).collect()
}

const DOWNLOAD_KEY: &str = "XDG_DOWNLOAD_DIR=";

fn user_dir(text: &str, home: &Path, key: &str) -> Option<PathBuf> {
    let value = text.lines().rev().find_map(|l| l.trim().strip_prefix(key))?.strip_prefix('"')?.strip_suffix('"')?;
    let dir = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    (dir.is_absolute() && dir != home).then_some(dir)
}

/// Sin carpeta de descargas en `user-dirs.dirs` (o desactivada), `~/Downloads`.
fn download_dir_in(text: &str, home: &Path) -> PathBuf {
    user_dir(text, home, DOWNLOAD_KEY).unwrap_or_else(|| home.join("Downloads"))
}

/// Un archivo con cerrojo en la carpeta de ejecucion del usuario (o en la de sus datos). El
/// cerrojo se suelta al soltar esto, y si el proceso muere.
#[derive(Debug)]
pub(super) struct Instance {
    file: File,
}

impl Drop for Instance {
    /// Cerrar no basta: el cerrojo es de la apertura, y un hijo que otro hilo acabe de bifurcar la
    /// comparte hasta su `execve`.
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

pub(super) fn acquire(app_id: &str) -> io::Result<Option<Instance>> {
    let dir = match absolute("XDG_RUNTIME_DIR") {
        Some(d) => d,
        None => local_data_dir()?,
    };
    let path = dir.join(format!("{app_id}.single-instance"));
    let file = private(OpenOptions::new().write(true).create(true).truncate(false)).open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Instance { file })),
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

pub(super) fn private(options: &mut OpenOptions) -> &mut OpenOptions {
    options.mode(0o600)
}

pub(super) fn create_private_dir_all(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

pub(super) fn mark_from_internet(_path: &Path) -> io::Result<()> {
    Err(unsupported("la marca de venido de internet"))
}

/// El temporal toma del que sustituye el dueno, el grupo, los atributos extendidos (tambien sus
/// listas de acceso) y los permisos, menos los de ejecutar como su dueno o su grupo (el nucleo
/// tambien los quita al escribir); despues, a disco y [`rename_over`]. Los enlaces duros del
/// anterior se quedan con lo de antes, como en Windows.
pub(super) fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    let old = std::fs::symlink_metadata(to)?;
    if !old.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "lo que se sustituye no es un archivo"));
    }
    let new = File::open(from)?;
    let now = new.metadata()?;
    if (now.uid(), now.gid()) != (old.uid(), old.gid()) {
        // Sin ser el dueno no se puede: falla antes de tocar nada.
        std::os::unix::fs::fchown(&new, Some(old.uid()), Some(old.gid()))?;
    }
    copy_attributes(to, &new)?;
    new.set_permissions(Permissions::from_mode(old.mode() & 0o777))?;
    new.sync_all()?;
    rename_over(from, to)
}

/// Los atributos extendidos de `from` que `to` no tenga ya. Un volumen sin ellos no tiene que
/// copiar, y las etiquetas de `security.` las pone el sistema.
fn copy_attributes(from: &Path, to: &File) -> io::Result<()> {
    let from = CString::new(from.as_os_str().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let names = match libc::read_sized(|buf, len| {
        // SAFETY: `from` termina en NUL; `buf` es escribible durante `len` (o nulo con 0).
        unsafe { libc::llistxattr(from.as_ptr(), buf.cast(), len) }
    }) {
        Err(e) if e.raw_os_error() == Some(libc::ENOTSUP) => return Ok(()),
        names => names?,
    };
    for name in names.split_inclusive(|&b| b == 0).filter_map(|n| CStr::from_bytes_with_nul(n).ok()) {
        let value = libc::read_sized(|buf, len| {
            // SAFETY: cadenas terminadas en NUL; `buf` es escribible durante `len` (o nulo con 0).
            unsafe { libc::lgetxattr(from.as_ptr(), name.as_ptr(), buf.cast(), len) }
        })?;
        // SAFETY: descriptor abierto; `name` termina en NUL y `value` vive durante la llamada.
        let set = unsafe { libc::fsetxattr(to.as_raw_fd(), name.as_ptr(), value.as_ptr().cast(), value.len(), libc::XATTR_CREATE) };
        if let Err(e) = libc::check(set)
            && e.kind() != io::ErrorKind::AlreadyExists
            && !name.to_bytes().starts_with(b"security.")
        {
            return Err(e);
        }
    }
    Ok(())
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

/// Lo que dice el portal de ajustes, seguido desde el bucle de eventos; el claro mientras no se sepa.
pub(super) fn prefers_dark_theme() -> bool {
    sillar_desktop::bus::dark()
}

pub(super) fn open_external(_url: &str) -> io::Result<()> {
    Err(unsupported("abrir un enlace en otra aplicacion"))
}

#[cfg(any(test, feature = "pruebas"))]
pub mod testing {
    use std::fs::{File, Permissions};
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    /// Mientras viva, el archivo no se deja leer; renombrarlo o borrarlo si (depende de su carpeta).
    #[derive(Debug)]
    pub struct Unreadable(PathBuf, Permissions);

    impl Drop for Unreadable {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, self.1.clone());
        }
    }

    /// Falla si aun asi se puede leer (el administrador).
    pub fn deny_reading(path: &Path) -> io::Result<Unreadable> {
        let before = std::fs::metadata(path)?.permissions();
        std::fs::set_permissions(path, Permissions::from_mode(0o000))?;
        let held = Unreadable(path.to_path_buf(), before);
        match File::open(path) {
            Err(_) => Ok(held),
            Ok(_) => Err(super::unsupported("impedir la lectura")),
        }
    }

    /// Si el volumen del archivo admite huecos, que aqui no se marcan.
    pub fn is_sparse(path: &Path) -> io::Result<bool> {
        match super::set_sparse(&File::open(path)?) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::Unsupported => Ok(false),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{LowMemoryMonitor, disk_space, memory_status, replace_file, set_sparse, write_atomic};
    use super::*;

    /// Como queda tras una bifurcacion: otro descriptor de la misma apertura.
    #[test]
    fn an_instance_is_released_even_if_a_child_still_shares_it() {
        let id = format!("sillar-sys-bifurcada-{}", random_u64().unwrap());
        let held = acquire(&id).unwrap().expect("libre");
        let shared = held.file.try_clone().unwrap();
        drop(held);
        assert!(acquire(&id).unwrap().is_some());
        drop(shared);
    }

    #[test]
    fn what_is_missing_says_so() {
        assert_eq!(LowMemoryMonitor::new().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(mark_from_internet(Path::new("a")).unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(open_external("mailto:a@b.c").unwrap_err().kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    fn an_open_file_is_known_until_it_is_closed() {
        let dir = folder("abierto");
        let path = dir.join("a");
        std::fs::write(&path, b"x").unwrap();
        assert!(!someone_has_open(&path).unwrap());
        let held = File::open(&path).unwrap();
        assert!(someone_has_open(&path).unwrap());
        drop(held);
        assert!(!someone_has_open(&path).unwrap());
        assert_eq!(someone_has_open(&dir.join("no")).unwrap_err().kind(), io::ErrorKind::NotFound);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sillar-sys-{name}-{}", random_u64().unwrap()));
        create_private_dir_all(&d.join("dentro")).unwrap();
        d
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().mode() & 0o7777
    }

    #[test]
    fn what_is_saved_is_only_for_the_user() {
        let d = folder("privado");
        assert_eq!((mode(&d), mode(&d.join("dentro"))), (0o700, 0o700));
        let f = d.join("datos");
        write_atomic(&f, b"v1").unwrap();
        assert_eq!(mode(&f), 0o600);
        // Uno que otro dejo abierto a todos se cierra al reescribirlo.
        std::fs::set_permissions(&f, Permissions::from_mode(0o644)).unwrap();
        write_atomic(&f, b"v2").unwrap();
        assert_eq!(mode(&f), 0o600);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_replaced_file_keeps_its_permissions_and_attributes() {
        let d = folder("sustituido");
        let (from, to) = (d.join("nuevo"), d.join("viejo"));
        std::fs::write(&from, b"nuevo").unwrap();
        assert_eq!(replace_file(&from, &to).unwrap_err().kind(), io::ErrorKind::NotFound, "ha de existir");
        std::fs::write(&to, b"viejo").unwrap();
        std::fs::set_permissions(&to, Permissions::from_mode(0o4750)).unwrap();
        let set = |path: &Path, name: &CStr, value: &[u8]| {
            let f = File::open(path).unwrap();
            // SAFETY: descriptor abierto; `name` termina en NUL y `value` vive durante la llamada.
            libc::check(unsafe { libc::fsetxattr(f.as_raw_fd(), name.as_ptr(), value.as_ptr().cast(), value.len(), 0) })
        };
        // Un volumen sin atributos de usuario no tiene que conservarlos.
        let attributes = set(&to, c"user.sillar.a", b"del viejo").is_ok();
        if attributes {
            set(&to, c"user.sillar.b", b"del viejo").unwrap();
            set(&from, c"user.sillar.b", b"del nuevo").unwrap();
        }
        replace_file(&from, &to).unwrap();
        assert!(!from.exists());
        assert_eq!(std::fs::read(&to).unwrap(), b"nuevo");
        assert_eq!(mode(&to), 0o750, "sin ejecutar como su dueno");
        if attributes {
            let get = |name: &CStr| {
                let path = CString::new(to.as_os_str().as_bytes()).unwrap();
                libc::read_sized(|buf, len| {
                    // SAFETY: cadenas terminadas en NUL; `buf` es escribible durante `len` (o nulo con 0).
                    unsafe { libc::lgetxattr(path.as_ptr(), name.as_ptr(), buf.cast(), len) }
                })
                .unwrap()
            };
            assert_eq!(get(c"user.sillar.a"), b"del viejo");
            assert_eq!(get(c"user.sillar.b"), b"del nuevo");
        }
        // Un enlace o una carpeta no se sustituyen asi.
        std::fs::write(&from, b"x").unwrap();
        std::os::unix::fs::symlink(&to, d.join("enlace")).unwrap();
        assert!(replace_file(&from, &d.join("enlace")).is_err() && replace_file(&from, &d.join("dentro")).is_err());
        assert_eq!(std::fs::read(&to).unwrap(), b"nuevo");
        std::fs::remove_dir_all(&d).unwrap();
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

    #[test]
    fn downloads_go_where_the_user_folders_say_or_to_downloads() {
        let home = Path::new("/casa/u");
        assert_eq!(download_dir_in("XDG_DOWNLOAD_DIR=\"$HOME/Descargas\"\n", home), Path::new("/casa/u/Descargas"));
        for text in ["", "XDG_DOWNLOAD_DIR=\"$HOME/\"\n", "XDG_DOWNLOAD_DIR=\"relativa\"\n"] {
            assert_eq!(download_dir_in(text, home), Path::new("/casa/u/Downloads"), "{text}");
        }
    }
}
