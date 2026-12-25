//! Lo que comparte con el otro crate de FFI del sistema (`rsm-sys-capture`): COM, Media Foundation y la carga
//! de bibliotecas del sistema, ademas de las macros `com_call!` y `dll_api!`. Nadie mas lo necesita.

use crate::w32;
use std::ffi::c_void;
use std::io;

pub use crate::media::com::{ComPtr, Combase, GUID, PROPVARIANT, guid, hr_check, init_thread, start_media_foundation};

/// Una DLL de System32, cargada mientras viva el proceso.
#[derive(Clone, Copy)]
pub struct SystemLibrary(*mut c_void);

// SAFETY: un HMODULE vale en todo el proceso, desde cualquier hilo.
unsafe impl Send for SystemLibrary {}

impl SystemLibrary {
    /// `name` es solo un nombre de archivo (`mf.dll`): una ruta se rechaza.
    pub fn load(name: &str) -> io::Result<SystemLibrary> {
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-') {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "nombre de biblioteca invalido"));
        }
        w32::load_system_library(name).map(SystemLibrary)
    }

    /// La direccion de una funcion exportada. `name` acaba en NUL.
    pub fn symbol(&self, name: &str) -> io::Result<*mut c_void> {
        if !name.ends_with('\0') {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "nombre de simbolo sin terminar"));
        }
        w32::proc_address(self.0, name)
    }

    /// Suelta la biblioteca: sin mas usuarios en el proceso, se descarga.
    ///
    /// # Safety
    /// No se vuelve a usar ninguna direccion que haya dado [`Self::symbol`], ni queda nada vivo
    /// que la biblioteca haya entregado.
    pub(crate) unsafe fn unload(&self) {
        // SAFETY: lo que promete quien llama a esta.
        unsafe { w32::free_library(self.0) };
    }
}
