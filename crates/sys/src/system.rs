//! Sistema: memoria global, aviso de memoria baja, carpetas, instancia unica, escritura
//! atomica de archivos, tema del sistema y apertura de esquemas externos.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;

use os::random_u64;
/// Si la sesion de este proceso esta desconectada (sin pantalla ni escritorio remoto que la
/// muestre). Entonces Windows puede no componer lo que DirectComposition pone en una ventana
/// nueva hasta que se vuelve a conectar. La sesion 0, la de los servicios, nunca cuenta como
/// desconectada. En Linux no hay sesiones de Windows que desconectar.
pub use os::session_disconnected;
#[cfg(windows)]
pub(crate) use windows::known_folder;

/// Solo para pruebas (caracteristica `pruebas`): lo que las pruebas de otros crates piden al sistema.
#[cfg(any(test, feature = "pruebas"))]
pub use os::testing;

/// Memoria fisica del sistema en bytes.
#[derive(Clone, Copy, Debug, Default)]
pub struct MemoryStatus {
    pub total_physical: u64,
    pub available_physical: u64,
    /// Porcentaje de memoria fisica en uso (0-100).
    pub load_percent: u32,
}

pub fn memory_status() -> io::Result<MemoryStatus> {
    os::memory_status()
}

/// Espacio del volumen que contiene `dir`, en bytes: (libre para este usuario, total).
pub fn disk_space(dir: &Path) -> io::Result<(u64, u64)> {
    os::disk_space(dir)
}

/// Marca `file` como disperso: lo que se salta al escribir o al alargarlo no se llena de ceros en
/// disco (en NTFS, escribir a 2 GiB del final tarda cerca de un segundo sin esto). Falla donde el
/// sistema de archivos no lo admite.
pub fn set_sparse(file: &File) -> io::Result<()> {
    os::set_sparse(file)
}

/// Si alguien, este proceso incluido, tiene abierto `file`: en Windows, que no se deje abrir sin
/// compartirlo con nadie (tambien lo dice de un archivo que no se puede abrir por otra causa). En
/// Linux, que no se conceda un permiso de escritura sobre el: solo se sabe de archivos del usuario y
/// donde el sistema de archivos los da; en los demas, error.
pub fn someone_has_open(file: &Path) -> io::Result<bool> {
    os::someone_has_open(file)
}

/// Version de Windows: (mayor, menor, compilacion). `None` si no se pudo leer o no es Windows.
pub fn windows_version() -> Option<(u32, u32, u32)> {
    os::windows_version()
}

/// Aviso del sistema de memoria fisica baja.
#[derive(Debug)]
pub struct LowMemoryMonitor(os::LowMemoryMonitor);

impl LowMemoryMonitor {
    pub fn new() -> io::Result<LowMemoryMonitor> {
        os::LowMemoryMonitor::new().map(LowMemoryMonitor)
    }

    /// Estado actual.
    pub fn is_low(&self) -> io::Result<bool> {
        self.0.is_low()
    }

    /// Espera hasta que la memoria este baja o pase `timeout`. Devuelve si esta baja.
    /// Pensado para un hilo de vigilancia; `None` espera sin limite.
    pub fn wait(&self, timeout: Option<Duration>) -> io::Result<bool> {
        self.0.wait(timeout)
    }
}

/// Carpeta de los programas del sistema (en Windows, System32).
pub fn system_directory() -> io::Result<PathBuf> {
    os::system_directory()
}

/// Si `path` esta en una unidad fija y local: no de red, ni extraible, ni optica. Una ruta que no
/// diga en cual esta no lo esta.
pub fn on_fixed_drive(path: &Path) -> bool {
    os::on_fixed_drive(path)
}

/// Carpeta de datos locales del usuario, consultada al sistema.
pub fn local_data_dir() -> io::Result<PathBuf> {
    os::local_data_dir()
}

/// Escritorio, documentos y descargas del usuario, donde el sistema diga que estan (pueden
/// haberse movido). Los que no se sepan no salen.
pub fn user_folders() -> Vec<PathBuf> {
    os::user_folders()
}

/// La carpeta de descargas del usuario (`user-dirs.dirs` o `~/Downloads`); `None` sin carpeta propia.
#[cfg(target_os = "linux")]
pub fn download_dir() -> Option<PathBuf> {
    os::download_dir()
}

/// Garantia de instancia unica en la sesion del usuario. Mientras viva, otra llamada a
/// [`SingleInstance::acquire`] con el mismo identificador devuelve `None`.
#[derive(Debug)]
pub struct SingleInstance {
    _lock: os::Instance,
}

impl SingleInstance {
    /// `app_id`: solo letras, digitos, `.`, `-` y `_` (maximo 100).
    pub fn acquire(app_id: &str) -> io::Result<Option<SingleInstance>> {
        if app_id.is_empty() || app_id.len() > 100 || !app_id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "identificador invalido"));
        }
        Ok(os::acquire(app_id)?.map(|lock| SingleInstance { _lock: lock }))
    }
}

/// Escribe `data` en `path` de forma atomica: archivo temporal en la misma carpeta,
/// volcado a disco y sustitucion con un solo renombrado. Ante un fallo, `path` conserva
/// su contenido anterior.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = write_temp(path, data)?;
    let result = rename_over(&tmp, path);
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Un temporal junto a `path` con `data`, ya en disco.
pub fn write_temp(path: &Path, data: &[u8]) -> io::Result<PathBuf> {
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let name = path.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "ruta sin nombre"))?;
    let mut tmp_name = OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(".{:016x}.tmp", random_u64()?));
    let tmp = dir.join(tmp_name);
    let written = private(OpenOptions::new().read(true).write(true).create_new(true)).open(&tmp).and_then(|mut f| {
        f.write_all(data)?;
        f.sync_all()
    });
    match written {
        Ok(()) => Ok(tmp),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Lo que se cree con `options` solo lo lee y lo escribe su usuario (0600). En Windows no cambia nada: el
/// archivo hereda los permisos de su carpeta. No toca los de uno que ya estaba.
pub fn private(options: &mut OpenOptions) -> &mut OpenOptions {
    os::private(options)
}

/// Como `std::fs::create_dir_all`, y las carpetas que se creen son solo de su usuario (0700 donde los
/// permisos son del archivo). Las que ya estaban no se tocan.
pub fn create_private_dir_all(dir: &Path) -> io::Result<()> {
    os::create_private_dir_all(dir)
}

/// Marca `path` como venido de internet, sin decir de donde. Falla donde el sistema no tiene la marca.
pub fn mark_from_internet(path: &Path) -> io::Result<()> {
    os::mark_from_internet(path)
}

/// Renombra `from` sobre `to`, sustituyendolo, sin volver hasta que esta en disco.
pub fn rename_over(from: &Path, to: &Path) -> io::Result<()> {
    os::rename_over(from, to)
}

/// Sustituye `to`, que ha de existir, por `from`, en el mismo volumen: `to` conserva sus
/// permisos, sus atributos y los flujos con nombre (en Linux, los atributos extendidos) que
/// `from` no traiga. Si no se pueden conservar, falla y `to` queda como estaba.
pub fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    os::replace_file(from, to)
}

/// Idiomas maximos que se devuelven.
const MAX_LANGUAGES: usize = 64;

/// Idiomas que el usuario prefiere para la interfaz segun el sistema, del mas al menos
/// preferido, como etiquetas BCP 47 (`es-ES`, `en-US`...). Con ellos la aplicacion decide
/// en que idioma mostrarse y cual pide a los sitios.
pub fn preferred_languages() -> io::Result<Vec<String>> {
    os::preferred_languages()
}

/// Si el usuario prefiere el tema oscuro para aplicaciones.
pub fn prefers_dark_theme() -> bool {
    os::prefers_dark_theme()
}

/// Motivo por el que se rechaza un URL externo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalUrlError {
    Empty,
    TooLong,
    NoScheme,
    ControlCharacter,
    /// Esquema que abriria archivos locales, ejecutables o el espacio de nombres del shell.
    ForbiddenScheme,
}

/// Longitud maxima de un URL externo.
pub const MAX_EXTERNAL_URL: usize = 2048;

/// Valida un URL para [`open_external`]: un esquema explicito (de al menos dos letras, para
/// no confundirlo con una unidad), sin caracteres de control y fuera de la lista prohibida.
/// Devuelve el esquema en minusculas.
pub fn validate_external_url(url: &str) -> Result<String, ExternalUrlError> {
    if url.is_empty() {
        return Err(ExternalUrlError::Empty);
    }
    if url.len() > MAX_EXTERNAL_URL {
        return Err(ExternalUrlError::TooLong);
    }
    if url.chars().any(|c| c.is_control() || c == ' ' || c == '"') {
        return Err(ExternalUrlError::ControlCharacter);
    }
    let colon = url.find(':').ok_or(ExternalUrlError::NoScheme)?;
    let scheme = &url[..colon];
    let valid = scheme.len() >= 2 && scheme.as_bytes()[0].is_ascii_alphabetic() && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b));
    if !valid {
        return Err(ExternalUrlError::NoScheme);
    }
    let scheme = scheme.to_ascii_lowercase();
    const FORBIDDEN: &[&str] = &[
        "file",
        "shell",
        "javascript",
        "vbscript",
        "data",
        "about",
        "res",
        "mk",
        "its",
        "ms-its",
        "hcp",
        "search-ms",
        "search",
        "ms-msdt",
        "ms-officecmd",
        "ms-appinstaller",
        "ms-cxh",
        "ms-cxh-full",
        "jar",
    ];
    if FORBIDDEN.contains(&scheme.as_str()) {
        return Err(ExternalUrlError::ForbiddenScheme);
    }
    Ok(scheme)
}

/// Abre `url` en la aplicacion registrada por el sistema para su esquema. El llamante es
/// responsable de haber pedido confirmacion al usuario.
pub fn open_external(url: &str) -> io::Result<()> {
    validate_external_url(url).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("{e:?}")))?;
    os::open_external(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_data() {
        let p = local_data_dir().unwrap();
        assert!(p.is_absolute() && p.is_dir(), "{p:?}");
    }

    #[test]
    fn single_instance() {
        let id = format!("sillar-sys-test-{}", random_u64().unwrap());
        let a = SingleInstance::acquire(&id).unwrap();
        assert!(a.is_some());
        assert!(SingleInstance::acquire(&id).unwrap().is_none());
        drop(a);
        assert!(SingleInstance::acquire(&id).unwrap().is_some());
        assert!(SingleInstance::acquire("a\\b").is_err());
    }

    #[test]
    fn atomic_write() {
        let dir = std::env::temp_dir().join(format!("sillar-sys-aw-{}", random_u64().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        let f = dir.join("datos.json");
        write_atomic(&f, b"uno").unwrap();
        write_atomic(&f, b"dos").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"dos");
        assert!(write_atomic(&dir.join("no-existe").join("x"), b"x").is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "sin temporales sueltos");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn external_urls() {
        assert_eq!(validate_external_url("mailto:a@b.c").unwrap(), "mailto");
        assert_eq!(validate_external_url("Zoommtg:join?x=1").unwrap(), "zoommtg");
        assert_eq!(validate_external_url("file:///c:/x"), Err(ExternalUrlError::ForbiddenScheme));
        assert_eq!(validate_external_url("C:\\Windows\\x.exe"), Err(ExternalUrlError::NoScheme));
        assert_eq!(validate_external_url("shell:startup"), Err(ExternalUrlError::ForbiddenScheme));
        assert_eq!(validate_external_url("ms-msdt:/id"), Err(ExternalUrlError::ForbiddenScheme));
        assert_eq!(validate_external_url("calc.exe"), Err(ExternalUrlError::NoScheme));
        assert_eq!(validate_external_url("a b:c"), Err(ExternalUrlError::ControlCharacter));
        assert_eq!(validate_external_url("x\n:y"), Err(ExternalUrlError::ControlCharacter));
        assert_eq!(validate_external_url(""), Err(ExternalUrlError::Empty));
        assert_eq!(validate_external_url(&"a".repeat(3000)), Err(ExternalUrlError::TooLong));
        // No se prueba open_external: abriria una aplicacion del usuario.
    }

    #[test]
    fn theme_query_does_not_fail() {
        let _ = prefers_dark_theme();
    }
}
