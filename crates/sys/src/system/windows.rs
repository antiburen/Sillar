//! Sistema en Windows: kernel32, el shell y el registro.

use super::{MAX_LANGUAGES, MemoryStatus};
use crate::w32::gui::{self, GUID, Ole32, Shell32};
use crate::w32::{self, k32};
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::time::Duration;

pub(super) use crate::w32::random_u64;

w32::dll_api! { struct Wtsapi32 from "wtsapi32.dll" {
    fn WTSQuerySessionInformationW(server: w32::HANDLE, session: u32, class: i32, buffer: *mut *mut u32, len: *mut u32) -> i32;
    fn WTSFreeMemory(p: *mut u32);
}}

/// Si la sesion de este proceso esta desconectada (sin pantalla ni escritorio remoto que la
/// muestre). Entonces Windows puede no componer lo que DirectComposition pone en una ventana
/// nueva hasta que se vuelve a conectar. La sesion 0, la de los servicios, nunca cuenta como
/// desconectada.
pub fn session_disconnected() -> bool {
    const CURRENT_SESSION: u32 = u32::MAX;
    const SESSION_INFO_EX: i32 = 25;
    const DISCONNECTED: u32 = 4; // WTSDisconnected
    let Ok(api) = Wtsapi32::get() else { return false };
    let (mut info, mut len) = (std::ptr::null_mut::<u32>(), 0u32);
    // SAFETY: las dos salidas son escribibles; NULL es este equipo.
    if unsafe { (api.WTSQuerySessionInformationW)(std::ptr::null_mut(), CURRENT_SESSION, SESSION_INFO_EX, &mut info, &mut len) } == 0 || info.is_null() {
        return false;
    }
    // WTSINFOEXW de nivel 1: Level (0), relleno, SessionId (8) y SessionState (12).
    // SAFETY: con al menos 16 bytes devueltos, los cuatro `u32` estan dentro del bloque.
    let disconnected = len >= 16 && unsafe { *info == 1 && *info.add(2) != 0 && *info.add(3) == DISCONNECTED };
    // SAFETY: bloque que devolvio la consulta.
    unsafe { (api.WTSFreeMemory)(info) };
    disconnected
}

pub(super) fn memory_status() -> io::Result<MemoryStatus> {
    let mut s = k32::MEMORYSTATUSEX { dwLength: size_of::<k32::MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: `s` es escribible y lleva su tamano.
    w32::check(unsafe { k32::GlobalMemoryStatusEx(&mut s) })?;
    Ok(MemoryStatus { total_physical: s.ullTotalPhys, available_physical: s.ullAvailPhys, load_percent: s.dwMemoryLoad })
}

pub(super) fn disk_space(dir: &Path) -> io::Result<(u64, u64)> {
    let w = w32::wide(dir.as_os_str())?;
    let (mut free, mut total, mut all_free) = (0u64, 0u64, 0u64);
    // SAFETY: `w` termina en NUL y las tres salidas son escribibles.
    w32::check(unsafe { k32::GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, &mut all_free) })?;
    Ok((free, total))
}

pub(super) fn someone_has_open(file: &Path) -> io::Result<bool> {
    use std::os::windows::fs::OpenOptionsExt;
    Ok(OpenOptions::new().read(true).share_mode(0).open(file).is_err())
}

pub(super) fn set_sparse(file: &File) -> io::Result<()> {
    const FSCTL_SET_SPARSE: u32 = 0x0009_00C4;
    let mut returned = 0;
    let null = std::ptr::null_mut();
    // SAFETY: el manejador es de `file`, que sigue abierto; sin datos de entrada ni de salida, y
    // abierto sin solapamiento.
    w32::check(unsafe { k32::DeviceIoControl(file.as_raw_handle(), FSCTL_SET_SPARSE, null, 0, null, 0, &mut returned, null) })
}

pub(super) fn windows_version() -> Option<(u32, u32, u32)> {
    let mut v = k32::OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<k32::OSVERSIONINFOW>() as u32,
        dwMajorVersion: 0,
        dwMinorVersion: 0,
        dwBuildNumber: 0,
        dwPlatformId: 0,
        szCSDVersion: [0; 128],
    };
    // SAFETY: `v` es escribible y lleva su tamano.
    let status = unsafe { k32::RtlGetVersion(&mut v) };
    (status == 0).then_some((v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber))
}

#[derive(Debug)]
pub(super) struct LowMemoryMonitor {
    handle: OwnedHandle,
}

impl LowMemoryMonitor {
    pub(super) fn new() -> io::Result<LowMemoryMonitor> {
        // SAFETY: llamada sin punteros.
        let h = unsafe { k32::CreateMemoryResourceNotification(k32::LowMemoryResourceNotification) };
        Ok(LowMemoryMonitor { handle: w32::owned_or_null(h)? })
    }

    pub(super) fn is_low(&self) -> io::Result<bool> {
        let mut b = 0;
        // SAFETY: handle valido y `b` escribible.
        w32::check(unsafe { k32::QueryMemoryResourceNotification(self.handle.as_raw_handle(), &mut b) })?;
        Ok(b != 0)
    }

    pub(super) fn wait(&self, timeout: Option<Duration>) -> io::Result<bool> {
        let ms = timeout.map_or(k32::INFINITE, |d| u32::try_from(d.as_millis()).unwrap_or(k32::INFINITE - 1).min(k32::INFINITE - 1));
        // SAFETY: handle valido.
        match unsafe { k32::WaitForSingleObject(self.handle.as_raw_handle(), ms) } {
            k32::WAIT_OBJECT_0 => Ok(true),
            k32::WAIT_TIMEOUT => Ok(false),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

pub(super) fn system_directory() -> io::Result<PathBuf> {
    let mut buf = [0u16; 512];
    // SAFETY: `buf` es escribible durante su longitud.
    let n = unsafe { k32::GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(OsString::from_wide(&buf[..n])))
}

/// La ruta ha de empezar por la letra de la unidad (`C:\...` o `\\?\C:\...`).
pub(super) fn on_fixed_drive(path: &Path) -> bool {
    let Some(Component::Prefix(p)) = path.components().next() else { return false };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = p.kind() else { return false };
    let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: cadena terminada en NUL que vive durante la llamada.
    unsafe { k32::GetDriveTypeW(root.as_ptr()) == k32::DRIVE_FIXED }
}

/// FOLDERID_LocalAppData.
pub(super) fn local_data_dir() -> io::Result<PathBuf> {
    known_folder(&gui::FOLDERID_LOCAL_APP_DATA)
}

pub(super) fn user_folders() -> Vec<PathBuf> {
    [gui::FOLDERID_DESKTOP, gui::FOLDERID_DOCUMENTS, gui::FOLDERID_DOWNLOADS].iter().filter_map(|id| known_folder(id).ok()).collect()
}

pub(crate) fn known_folder(id: &GUID) -> io::Result<PathBuf> {
    let shell = Shell32::get()?;
    let ole = Ole32::get()?;
    let mut p: *mut u16 = std::ptr::null_mut();
    // SAFETY: GUID constante valido; `p` recibe una cadena que hay que liberar con CoTaskMemFree.
    let hr = unsafe { (shell.SHGetKnownFolderPath)(id, 0, std::ptr::null_mut(), &mut p) };
    let result = if hr < 0 || p.is_null() {
        Err(io::Error::from_raw_os_error(hr))
    } else {
        let mut n = 0usize;
        // SAFETY: el sistema devuelve una cadena terminada en NUL; se recorre hasta el NUL.
        while unsafe { *p.add(n) } != 0 && n < 32_768 {
            n += 1;
        }
        // SAFETY: `n` unidades validas leidas arriba.
        let s = unsafe { std::slice::from_raw_parts(p, n) };
        Ok(PathBuf::from(OsString::from_wide(s)))
    };
    if !p.is_null() {
        // SAFETY: memoria reservada por SHGetKnownFolderPath para el llamante.
        unsafe { (ole.CoTaskMemFree)(p.cast()) };
    }
    result
}

/// Un mutex con nombre en la sesion.
#[derive(Debug)]
pub(super) struct Instance {
    _mutex: OwnedHandle,
}

pub(super) fn acquire(app_id: &str) -> io::Result<Option<Instance>> {
    let name = w32::wide(format!("Local\\{app_id}.single-instance"))?;
    // SAFETY: nombre valido terminado en NUL; sin atributos (DACL por defecto del usuario).
    let h = unsafe { k32::CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    let err = io::Error::last_os_error();
    let handle = w32::owned_or_null(h)?;
    if err.raw_os_error() == Some(k32::ERROR_ALREADY_EXISTS) {
        return Ok(None);
    }
    Ok(Some(Instance { _mutex: handle }))
}

pub(super) fn rename_over(from: &Path, to: &Path) -> io::Result<()> {
    let from = w32::wide(from)?;
    let to = w32::wide(to)?;
    // SAFETY: rutas validas terminadas en NUL.
    w32::check(unsafe { k32::MoveFileExW(from.as_ptr(), to.as_ptr(), k32::MOVEFILE_REPLACE_EXISTING | k32::MOVEFILE_WRITE_THROUGH) })
}

/// Los permisos son los que se heredan de la carpeta.
pub(super) fn private(options: &mut OpenOptions) -> &mut OpenOptions {
    options
}

pub(super) fn create_private_dir_all(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)
}

/// El flujo `Zone.Identifier` con la zona 3.
pub(super) fn mark_from_internet(path: &Path) -> io::Result<()> {
    let mut stream = path.as_os_str().to_os_string();
    stream.push(":Zone.Identifier");
    std::fs::write(PathBuf::from(stream), b"[ZoneTransfer]\r\nZoneId=3\r\n")
}

/// `ReplaceFileW`.
pub(super) fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    let from = w32::wide(from)?;
    let to = w32::wide(to)?;
    let none = std::ptr::null();
    // SAFETY: rutas validas terminadas en NUL; sin copia de seguridad ni parametros reservados.
    w32::check(unsafe { k32::ReplaceFileW(to.as_ptr(), from.as_ptr(), none, 0, std::ptr::null(), std::ptr::null()) })
}

/// Unidades UTF-16 maximas de la lista de idiomas.
const MAX_LANGUAGE_UNITS: u32 = 16 * 1024;

pub(super) fn preferred_languages() -> io::Result<Vec<String>> {
    let (mut count, mut len) = (0u32, 0u32);
    // SAFETY: con bufer nulo solo se escribe el tamano necesario en `len`.
    w32::check(unsafe { k32::GetUserPreferredUILanguages(k32::MUI_LANGUAGE_NAME, &mut count, std::ptr::null_mut(), &mut len) })?;
    if len == 0 {
        return Ok(Vec::new());
    }
    if len > MAX_LANGUAGE_UNITS {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "lista de idiomas demasiado larga"));
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` es escribible durante `len` unidades.
    w32::check(unsafe { k32::GetUserPreferredUILanguages(k32::MUI_LANGUAGE_NAME, &mut count, buf.as_mut_ptr(), &mut len) })?;
    buf.truncate(len as usize);
    Ok(parse_multi_sz(&buf))
}

/// Lista `a\0b\0\0` a cadenas, sin vacias ni repetidas.
fn parse_multi_sz(buf: &[u16]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in buf.split(|&c| c == 0).filter(|p| !p.is_empty()) {
        let s = String::from_utf16_lossy(part);
        if !out.contains(&s) && out.len() < MAX_LANGUAGES {
            out.push(s);
        }
    }
    out
}

pub(super) fn prefers_dark_theme() -> bool {
    let key = w32::wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").unwrap_or_default();
    let val = w32::wide("AppsUseLightTheme").unwrap_or_default();
    let mut data: u32 = 1;
    let mut len = 4u32;
    // SAFETY: cadenas terminadas en NUL; `data` tiene 4 bytes y se pide un DWORD.
    let r = unsafe {
        k32::RegGetValueW(k32::HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), k32::RRF_RT_REG_DWORD, std::ptr::null_mut(), (&raw mut data).cast(), &mut len)
    };
    r == 0 && data == 0
}

pub(super) fn open_external(url: &str) -> io::Result<()> {
    let shell = Shell32::get()?;
    let verb = w32::wide("open")?;
    let file = w32::wide(url)?;
    // SAFETY: estructura inicializada a cero con su tamano; las cadenas viven durante la llamada.
    let mut info: gui::SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<gui::SHELLEXECUTEINFOW>() as u32;
    info.fMask = 0x100; // SEE_MASK_NOASYNC
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.nShow = 1;
    // SAFETY: `info` es valida y sus punteros viven durante la llamada.
    w32::check(unsafe { (shell.ShellExecuteExW)(&mut info) })
}

#[cfg(any(test, feature = "pruebas"))]
pub mod testing {
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Path;

    /// Mientras viva, nadie mas puede leer el archivo (ni escribirlo ni borrarlo).
    #[derive(Debug)]
    pub struct Unreadable(#[allow(dead_code, reason = "se guarda para soltarlo al final")] File);

    pub fn deny_reading(path: &Path) -> io::Result<Unreadable> {
        OpenOptions::new().read(true).share_mode(0).open(path).map(Unreadable)
    }

    /// Si el archivo esta marcado como disperso.
    pub fn is_sparse(path: &Path) -> io::Result<bool> {
        const SPARSE: u32 = 0x200;
        Ok(std::fs::metadata(path)?.file_attributes() & SPARSE != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{LowMemoryMonitor, memory_status, preferred_languages};
    use super::{Duration, parse_multi_sz};

    #[test]
    fn languages() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(parse_multi_sz(&w("es-ES\0en-US\0es-ES\0\0")), ["es-ES", "en-US"]);
        assert!(parse_multi_sz(&w("\0\0")).is_empty());
        let langs = preferred_languages().unwrap();
        assert!(!langs.is_empty());
        assert!(langs.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')), "{langs:?}");
    }

    #[test]
    fn memory() {
        let s = memory_status().unwrap();
        assert!(s.total_physical > 0 && s.available_physical <= s.total_physical);
        let m = LowMemoryMonitor::new().unwrap();
        let _ = m.is_low().unwrap();
        let _ = m.wait(Some(Duration::from_millis(1))).unwrap();
    }
}
