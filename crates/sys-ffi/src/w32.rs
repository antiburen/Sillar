//! Tipos de Win32 y utilidades comunes; las declaraciones estan en [`crate::k32`].
//!
//! Solo `kernel32`, `advapi32` y `bcrypt` se enlazan de forma estatica: no importan
//! `user32`, de modo que un proceso con win32k desactivado puede cargarlas. Todo lo
//! grafico (user32, gdi32, dwmapi, imm32, shell32, comdlg32, userenv...) se resuelve en
//! tiempo de ejecucion con [`dll_api!`] y solo lo carga quien lo usa.

use crate::k32;
use std::ffi::{OsStr, c_void};
use std::io;
use std::os::windows::ffi::OsStrExt;

pub type HANDLE = *mut c_void;
pub type HWND = *mut c_void;
pub type HMODULE = *mut c_void;
pub type BOOL = i32;
pub type PSID = *mut c_void;
pub type HRESULT = i32;

pub const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;

/// Convierte a UTF-16 terminado en NUL. Falla si hay un NUL interior.
pub fn wide(s: impl AsRef<OsStr>) -> io::Result<Vec<u16>> {
    let mut v: Vec<u16> = s.as_ref().encode_wide().collect();
    if v.contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "NUL interior"));
    }
    v.push(0);
    Ok(v)
}

/// UTF-16 sin terminador a `String` (sustituye unidades invalidas).
pub fn from_wide(s: &[u16]) -> String {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

pub fn check(ok: BOOL) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

pub fn check_hr(hr: HRESULT) -> io::Result<()> {
    if hr < 0 { Err(io::Error::from_raw_os_error(hr)) } else { Ok(()) }
}

/// Carga una DLL solo desde System32 (nunca desde el directorio de la aplicacion).
pub fn load_system_library(name: &str) -> io::Result<HMODULE> {
    let w = wide(name)?;
    // SAFETY: `w` es una cadena UTF-16 terminada en NUL que vive durante la llamada.
    let m = unsafe { k32::LoadLibraryExW(w.as_ptr(), std::ptr::null_mut(), k32::LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if m.is_null() { Err(io::Error::last_os_error()) } else { Ok(m) }
}

/// Suelta una biblioteca cargada con [`load_system_library`].
///
/// # Safety
/// No se vuelve a usar nada que dependa de que siga cargada.
pub unsafe fn free_library(module: HMODULE) {
    // SAFETY: `module` lo devolvio LoadLibrary y quien llama ya no depende de el. Si fallara,
    // solo se quedaria cargada.
    unsafe { k32::FreeLibrary(module) };
}

/// Resuelve un simbolo. `name` debe terminar en NUL.
pub(crate) fn proc_address(module: HMODULE, name: &str) -> io::Result<*mut c_void> {
    debug_assert!(name.ends_with('\0'));
    // SAFETY: `module` es un modulo cargado y `name` termina en NUL.
    let p = unsafe { k32::GetProcAddress(module, name.as_ptr()) };
    if p.is_null() { Err(io::Error::new(io::ErrorKind::Unsupported, format!("falta {}", name.trim_end_matches('\0')))) } else { Ok(p) }
}

/// Genera una tabla de funciones resuelta en tiempo de ejecucion desde una DLL de System32.
/// La DLL no se descarga nunca, por lo que los punteros son validos para siempre.
#[doc(hidden)]
#[macro_export]
macro_rules! dll_api {
    // Solo la tabla: quien carga la biblioteca decide cuando soltarla, y con ella la tabla.
    ($vis:vis struct $name:ident {
        $( fn $f:ident ( $($a:ident : $t:ty),* $(,)? ) $(-> $r:ty)? ; )*
    }) => {
        #[allow(non_snake_case)]
        $vis struct $name { $( pub $f: unsafe extern "system" fn($($t),*) $(-> $r)?, )* }
        impl $name {
            fn load_from(module: &$crate::SystemLibrary) -> std::io::Result<Self> {
                Ok(Self { $( $f: {
                    let p = module.symbol(concat!(stringify!($f), "\0"))?;
                    // SAFETY: el simbolo exportado tiene exactamente esta firma segun la
                    // documentacion de Win32, y vale mientras la DLL siga cargada.
                    unsafe { std::mem::transmute::<*mut std::ffi::c_void, unsafe extern "system" fn($($t),*) $(-> $r)?>(p) }
                }, )* })
            }
        }
    };
    ($vis:vis struct $name:ident from $dll:literal {
        $( fn $f:ident ( $($a:ident : $t:ty),* $(,)? ) $(-> $r:ty)? ; )*
    }) => {
        $crate::dll_api! { $vis struct $name { $( fn $f ( $($a : $t),* ) $(-> $r)? ; )* } }
        impl $name {
            /// La DLL queda cargada para siempre.
            fn load() -> std::io::Result<Self> {
                Self::load_from(&$crate::SystemLibrary::load($dll)?)
            }
            /// Tabla compartida del proceso; el error de carga se conserva.
            pub fn get() -> std::io::Result<&'static Self> {
                static CELL: std::sync::OnceLock<Result<$name, (std::io::ErrorKind, String)>> = std::sync::OnceLock::new();
                match CELL.get_or_init(|| Self::load().map_err(|e| (e.kind(), e.to_string()))) {
                    Ok(t) => Ok(t),
                    Err((k, m)) => Err(std::io::Error::new(*k, format!("{}: {}", $dll, m))),
                }
            }
        }
    };
}

/// Bytes aleatorios del generador del sistema (CNG).
pub fn random_bytes(buf: &mut [u8]) -> io::Result<()> {
    let len = u32::try_from(buf.len()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // SAFETY: `buf` es escribible durante `len` bytes; algoritmo NULL con la bandera del
    // generador preferido del sistema es el uso documentado.
    let st = unsafe { k32::BCryptGenRandom(std::ptr::null_mut(), buf.as_mut_ptr(), len, 2) };
    if st < 0 { Err(io::Error::other(format!("BCryptGenRandom 0x{st:08x}"))) } else { Ok(()) }
}

pub fn random_u64() -> io::Result<u64> {
    let mut b = [0u8; 8];
    random_bytes(&mut b)?;
    Ok(u64::from_le_bytes(b))
}
