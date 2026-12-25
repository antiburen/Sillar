//! Una DLL de System32 y sus simbolos.

use crate::w32;
use std::ffi::c_void;
use std::io;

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

    /// Un modulo que ya esta cargado, del que se quieren simbolos.
    ///
    /// # Safety
    /// `module` es nulo o el HMODULE de un modulo que no se descarga mientras se use lo que se resuelva de el.
    pub unsafe fn loaded(module: w32::HMODULE) -> SystemLibrary {
        SystemLibrary(module)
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
    pub unsafe fn unload(&self) {
        // SAFETY: lo que promete quien llama a esta.
        unsafe { w32::free_library(self.0) };
    }
}
