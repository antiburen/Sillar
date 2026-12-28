//! Lo que el instalador necesita de Windows: valores del registro del usuario, accesos directos, carpetas
//! conocidas, el aviso de asociaciones y las DLL solo de System32. Nunca escribe en `HKEY_LOCAL_MACHINE`.

use crate::w32::gui::{self, GUID, User32};
use crate::w32::{self, k32};
use sillar_sys_ffi::com::{self, ComPtr};
use sillar_sys_ffi::com_call;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::Command;

w32::dll_api! { struct Advapi32 from "advapi32.dll" {
    fn RegSetKeyValueW(root: isize, key: *const u16, name: *const u16, kind: u32, data: *const u8, len: u32) -> i32;
    fn RegDeleteKeyValueW(root: isize, key: *const u16, name: *const u16) -> i32;
    fn RegDeleteKeyW(root: isize, key: *const u16) -> i32;
}}

w32::dll_api! { struct Notify from "shell32.dll" {
    fn SHChangeNotify(event: i32, flags: u32, first: *const u16, second: *const u16);
}}

w32::dll_api! { struct Loader from "kernel32.dll" {
    fn SetDefaultDllDirectories(flags: u32) -> i32;
}}

w32::dll_api! { struct Rename from "kernel32.dll" {
    fn SetFileInformationByHandle(file: isize, class: i32, info: *const u8, len: u32) -> i32;
}}

const REG_SZ: u32 = 1;
const REG_DWORD: u32 = 4;
/// `RegGetValueW`: solo `REG_SZ`.
const RRF_RT_REG_SZ: u32 = 2;
const ERROR_FILE_NOT_FOUND: i32 = 2;
/// Unidades UTF-16 maximas de un texto que se lee.
const MAX_VALUE_UNITS: usize = 32 * 1024;

fn status(code: i32) -> io::Result<()> {
    if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code)) }
}

fn missing_is_done(code: i32) -> io::Result<()> {
    if code == ERROR_FILE_NOT_FOUND { Ok(()) } else { status(code) }
}

/// Una raiz del registro donde escribir: la del usuario o, en las pruebas, un archivo privado.
#[derive(Debug)]
pub struct Hive(isize);

impl Hive {
    /// `HKEY_CURRENT_USER`.
    pub fn current_user() -> Hive {
        Hive(k32::HKEY_CURRENT_USER)
    }

    /// Escribe un texto; crea la clave si falta. `name` vacio es el valor por omision.
    pub fn set_string(&self, key: &str, name: &str, value: &str) -> io::Result<()> {
        let data: Vec<u8> = w32::wide(value)?.iter().flat_map(|u| u.to_le_bytes()).collect();
        self.set(key, name, REG_SZ, &data)
    }

    pub fn set_dword(&self, key: &str, name: &str, value: u32) -> io::Result<()> {
        self.set(key, name, REG_DWORD, &value.to_le_bytes())
    }

    fn set(&self, key: &str, name: &str, kind: u32, data: &[u8]) -> io::Result<()> {
        let (key, name) = (w32::wide(key)?, w32::wide(name)?);
        let len = u32::try_from(data.len()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let api = Advapi32::get()?;
        // SAFETY: cadenas terminadas en NUL y `data` legible durante `len` bytes.
        status(unsafe { (api.RegSetKeyValueW)(self.0, key.as_ptr(), name.as_ptr(), kind, data.as_ptr(), len) })
    }

    /// El texto de un valor; `None` si no existe.
    pub fn string(&self, key: &str, name: &str) -> io::Result<Option<String>> {
        let (key, name) = (w32::wide(key)?, w32::wide(name)?);
        let mut buf = vec![0u16; MAX_VALUE_UNITS];
        let mut len = (buf.len() * 2) as u32;
        let (none, data) = (std::ptr::null_mut(), buf.as_mut_ptr().cast());
        // SAFETY: cadenas terminadas en NUL; `data` es escribible durante `len` bytes.
        let code = unsafe { k32::RegGetValueW(self.0, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, none, data, &mut len) };
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        status(code)?;
        Ok(Some(w32::from_wide(&buf[..(len as usize / 2).min(buf.len())])))
    }

    /// Borra un valor; que no exista no es un error.
    pub fn delete_value(&self, key: &str, name: &str) -> io::Result<()> {
        let (key, name) = (w32::wide(key)?, w32::wide(name)?);
        let api = Advapi32::get()?;
        // SAFETY: cadenas terminadas en NUL.
        missing_is_done(unsafe { (api.RegDeleteKeyValueW)(self.0, key.as_ptr(), name.as_ptr()) })
    }

    /// Borra una clave con sus valores. Con subclaves falla y queda como esta.
    pub fn delete_key(&self, key: &str) -> io::Result<()> {
        let key = w32::wide(key)?;
        let api = Advapi32::get()?;
        // SAFETY: cadena terminada en NUL.
        missing_is_done(unsafe { (api.RegDeleteKeyW)(self.0, key.as_ptr()) })
    }
}

const fn iid(data1: u32) -> com::GUID {
    com::guid(data1, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46])
}

const CLSID_SHELL_LINK: com::GUID = iid(0x0002_1401);
const IID_SHELL_LINK_W: com::GUID = iid(0x0002_14F9);
const IID_PERSIST_FILE: com::GUID = iid(0x0000_010B);

/// Crea (o sustituye) el acceso directo `link` al programa `target`, con su icono y su carpeta.
pub fn create_shortcut(link: &Path, target: &Path, description: &str) -> io::Result<()> {
    com::init_thread()?;
    let api = com::Combase::get()?;
    let mut out = std::ptr::null_mut();
    // SAFETY: GUID constantes; `out` recibe una referencia. 1 = CLSCTX_INPROC_SERVER.
    let shell_link = unsafe {
        let hr = (api.CoCreateInstance)(&CLSID_SHELL_LINK, std::ptr::null_mut(), 1, &IID_SHELL_LINK_W, &mut out);
        ComPtr::from_out(hr, out)?
    };
    let file = shell_link.query(&IID_PERSIST_FILE)?;
    let folder = w32::wide(target.parent().unwrap_or(Path::new("")))?;
    let (target, link, description) = (w32::wide(target)?, w32::wide(link)?, w32::wide(description)?);
    let this = shell_link.as_ptr();
    // SAFETY: posiciones de `IShellLinkW` (SetDescription 7, SetWorkingDirectory 9, SetIconLocation 17,
    // SetPath 20) y de `IPersistFile` (Save 6); las cadenas terminan en NUL y viven durante las llamadas.
    unsafe {
        com::hr_check(com_call!(this, 20, fn(*const u16) -> i32, target.as_ptr()))?;
        com::hr_check(com_call!(this, 7, fn(*const u16) -> i32, description.as_ptr()))?;
        com::hr_check(com_call!(this, 9, fn(*const u16) -> i32, folder.as_ptr()))?;
        com::hr_check(com_call!(this, 17, fn(*const u16, i32) -> i32, target.as_ptr(), 0))?;
        com::hr_check(com_call!(file.as_ptr(), 6, fn(*const u16, i32) -> i32, link.as_ptr(), 1))
    }
}

/// Abre `path` para leerlo y poder renombrarlo con [`rename_open`]: mientras siga abierto nadie mas
/// lo escribe, lo borra ni lo renombra. Vale para el programa que se esta ejecutando. Un enlace se abre
/// a si mismo, no lo que senala.
pub fn open_to_rename(path: &Path) -> io::Result<File> {
    const GENERIC_READ: u32 = 0x8000_0000;
    const DELETE: u32 = 0x0001_0000;
    const SHARE_READ: u32 = 1;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const WRITE_THROUGH: u32 = 0x8000_0000;
    OpenOptions::new().access_mode(GENERIC_READ | DELETE).share_mode(SHARE_READ).custom_flags(OPEN_REPARSE_POINT | WRITE_THROUGH).open(path)
}

/// `FILE_RENAME_INFO`: el nombre sigue a la cabecera.
#[repr(C)]
struct RenameInfo {
    replace: u32,
    root: isize,
    length: u32,
    name: [u16; 1],
}

/// Renombra el archivo abierto con [`open_to_rename`] a la ruta completa `to`, sustituyendo lo que haya,
/// en un solo paso. Falla si `to` se esta ejecutando y no tiene otro enlace fisico.
pub fn rename_open(file: &File, to: &Path) -> io::Result<()> {
    const FILE_RENAME_INFO: i32 = 3;
    let name = w32::wide(to)?;
    let at = std::mem::offset_of!(RenameInfo, name);
    let bytes = at + name.len() * 2;
    // En palabras de 64 bits, para que la cabecera quede alineada.
    let mut buffer = vec![0u64; bytes.div_ceil(8)];
    let len = u32::try_from(buffer.len() * 8).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let start = buffer.as_mut_ptr().cast::<u8>();
    let api = Rename::get()?;
    // SAFETY: `buffer` tiene `len` bytes, alineados, donde caben la cabecera y el nombre con su NUL; el
    // manejador es de `file`, vivo durante la llamada.
    let ok = unsafe {
        start.cast::<u32>().write(1);
        start.add(std::mem::offset_of!(RenameInfo, length)).cast::<u32>().write(((name.len() - 1) * 2) as u32);
        std::ptr::copy_nonoverlapping(name.as_ptr(), start.add(at).cast::<u16>(), name.len());
        (api.SetFileInformationByHandle)(file.as_raw_handle() as isize, FILE_RENAME_INFO, start, len)
    };
    w32::check(ok)
}

/// La orden para lanzar **sin aislar** otra copia del programa, al cambiar de version. Hereda lo que este
/// proceso tenga heredable: solo se usa cuando no esta creando procesos aislados (antes de la primera
/// ventana, tras el cierre o en el que activa).
#[expect(clippy::disallowed_methods, reason = "el cambio de version lanza sin renderizadores en creacion")]
pub fn program_command(program: &Path) -> Command {
    Command::new(program)
}

/// Carpetas del usuario donde instala, segun Windows.
#[derive(Debug, Clone)]
pub struct Folders {
    /// Donde van los programas instalados solo para el usuario.
    pub programs: PathBuf,
    /// La de los accesos del menu Inicio.
    pub start_menu: PathBuf,
    pub desktop: PathBuf,
}

const FOLDERID_PROGRAMS: GUID = GUID { data1: 0xA77F_5D77, data2: 0x2E2B, data3: 0x44C3, data4: [0xA6, 0xA2, 0xAB, 0xA6, 0x01, 0x05, 0x4A, 0x51] };
const FOLDERID_USER_PROGRAM_FILES: GUID = GUID { data1: 0x5CD7_AEE2, data2: 0x2219, data3: 0x4A67, data4: [0xB8, 0x5D, 0x6C, 0x9C, 0xE1, 0x56, 0x60, 0xCB] };

pub fn folders() -> io::Result<Folders> {
    use crate::system::known_folder;
    // La de programas del usuario no existe hasta que algo se instala en ella: entonces Windows no
    // la da, y es la de siempre.
    let programs = match known_folder(&FOLDERID_USER_PROGRAM_FILES) {
        Ok(p) => p,
        Err(_) => crate::system::local_data_dir()?.join("Programs"),
    };
    Ok(Folders { programs, start_menu: known_folder(&FOLDERID_PROGRAMS)?, desktop: known_folder(&gui::FOLDERID_DESKTOP)? })
}

/// Avisa al shell de que han cambiado las asociaciones de archivos.
pub fn associations_changed() {
    const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
    if let Ok(api) = Notify::get() {
        // SAFETY: con este suceso las dos rutas son nulas (SHCNF_IDLIST = 0).
        unsafe { (api.SHChangeNotify)(SHCNE_ASSOCCHANGED, 0, std::ptr::null(), std::ptr::null()) };
    }
}

/// Para el instalador, que se ejecuta desde la carpeta de descargas: lo que se cargue desde ahora sale
/// solo de System32, y sus avisos no se ven borrosos. Las importaciones del propio exe ya estan cargadas.
pub fn prepare_installer_process() {
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
    if let Ok(api) = Loader::get() {
        // SAFETY: llamada sin punteros.
        unsafe { (api.SetDefaultDllDirectories)(LOAD_LIBRARY_SEARCH_SYSTEM32) };
    }
    if let Ok(u) = User32::get() {
        // SAFETY: llamada sin punteros; -4 es «por monitor v2».
        unsafe { (u.SetProcessDpiAwarenessContext)(-4) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    w32::dll_api! { struct AppHive from "advapi32.dll" {
        fn RegLoadAppKeyW(file: *const u16, key: *mut isize, access: u32, options: u32, reserved: u32) -> i32;
        fn RegCloseKey(key: isize) -> i32;
    }}

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sillar-sys-install-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Contra un archivo de registro privado (`RegLoadAppKeyW`): ni `HKCU` ni `HKLM`.
    #[test]
    fn values_and_keys_in_a_private_hive() {
        let d = scratch("registro");
        let file = w32::wide(d.join("privado.dat")).unwrap();
        let mut root = 0isize;
        let api = AppHive::get().unwrap();
        // SAFETY: cadena terminada en NUL y `root` escribible; 0xF003F = KEY_ALL_ACCESS.
        status(unsafe { (api.RegLoadAppKeyW)(file.as_ptr(), &mut root, 0xF003F, 0, 0) }).unwrap();
        let hive = Hive(root);
        let key = r"Software\Ejemplo\shell\open\command";
        assert_eq!(hive.string(key, "").unwrap(), None);
        hive.set_string(key, "", "\"C:\\con espacios\\ñ.exe\" \"%1\"").unwrap();
        hive.set_string(key, "URL Protocol", "").unwrap();
        hive.set_dword(key, "NoModify", 1).unwrap();
        assert_eq!(hive.string(key, "").unwrap().as_deref(), Some("\"C:\\con espacios\\ñ.exe\" \"%1\""));
        assert_eq!(hive.string(key, "URL Protocol").unwrap().as_deref(), Some(""));
        assert!(hive.string(key, "NoModify").is_err(), "no es un texto");
        hive.delete_value(key, "URL Protocol").unwrap();
        hive.delete_value(key, "URL Protocol").unwrap();
        assert_eq!(hive.string(key, "URL Protocol").unwrap(), None);
        assert!(hive.delete_key(r"Software\Ejemplo").is_err(), "tiene subclaves");
        assert!(hive.string(key, "").unwrap().is_some());
        for k in [key, r"Software\Ejemplo\shell\open", r"Software\Ejemplo\shell", r"Software\Ejemplo"] {
            hive.delete_key(k).unwrap();
        }
        hive.delete_key(r"Software\Ejemplo").unwrap();
        assert_eq!(hive.string(key, "").unwrap(), None);
        // SAFETY: la clave que se cargo arriba, que ya no se usa.
        unsafe { (api.RegCloseKey)(root) };
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_shortcut_is_written_where_asked() {
        let d = scratch("acceso");
        let (link, target) = (d.join("Acceso.lnk"), d.join("destino-ñ.exe"));
        std::fs::write(&target, b"x").unwrap();
        create_shortcut(&link, &target, "Navegador").unwrap();
        create_shortcut(&link, &target, "Navegador").unwrap();
        let data = std::fs::read(&link).unwrap();
        assert_eq!(data[..8], [0x4C, 0, 0, 0, 0x01, 0x14, 0x02, 0x00], "cabecera de acceso directo");
        let name: Vec<u8> = "destino-ñ.exe".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(data.windows(name.len()).any(|w| w == name), "apunta al programa");
        assert!(create_shortcut(&d.join("no").join("x.lnk"), &target, "").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_open_file_is_renamed_over_another_and_nobody_else_touches_it() {
        let d = scratch("renombrar");
        let (from, to) = (d.join("nuevo-ñ.bin"), d.join("puesto.bin"));
        std::fs::write(&from, b"nuevo").unwrap();
        std::fs::write(&to, b"viejo").unwrap();
        let held = open_to_rename(&from).unwrap();
        assert!(OpenOptions::new().write(true).open(&from).is_err());
        assert!(std::fs::remove_file(&from).is_err());
        assert!(std::fs::rename(&from, d.join("otro")).is_err());
        assert_eq!(std::fs::read(&from).unwrap(), b"nuevo", "leerlo si se puede");
        rename_open(&held, &to).unwrap();
        drop(held);
        assert!(!from.exists());
        assert_eq!(std::fs::read(&to).unwrap(), b"nuevo");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn known_folders_are_asked_to_windows() {
        let f = folders().unwrap();
        assert!([&f.programs, &f.start_menu, &f.desktop].iter().all(|p| p.is_absolute()), "{f:?}");
        assert!(f.start_menu.is_dir());
    }
}
