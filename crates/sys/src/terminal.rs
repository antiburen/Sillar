//! Una linea tecleada en la terminal sin que se vea: la frase de una clave. Solo desde una terminal
//! de verdad; con la entrada redirigida hay error, nunca una lectura a la vista.

use std::io;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;

/// Lo mas largo que se admite, en bytes.
pub const MAX_SECRET: usize = 1024;

/// Lo tecleado, en UTF-8 y sin el fin de linea. Se borra al soltarse.
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        crate::memory::wipe(&mut self.0);
    }
}

/// Espera una linea tecleada, sin eco.
pub fn read_secret() -> io::Result<Secret> {
    os::read_secret()
}
