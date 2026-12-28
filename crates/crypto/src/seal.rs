//! Sellado de los secretos del perfil: DPAPI en Windows y, en Linux, una clave de 256 bits guardada en un archivo del
//! propio perfil ([`profile_key`]).
//!
//! Sin con que sellar (en Linux, antes de [`open`] o si la clave no se puede usar) las dos contestan que no estan:
//! quien las llama no guarda nada antes que guardarlo en claro, y no toca lo que no puede abrir.

use std::path::Path;

pub use sillar_sys::crypto::CryptoError;

#[cfg(target_os = "linux")]
pub mod profile_key;

/// Con que se protege lo que se sella.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protection {
    /// La cuenta del usuario, por el sistema.
    System,
    /// La clave del perfil: no protege de otros programas del mismo usuario, que pueden leerla.
    ProfileKey,
    /// Nada: no se sella.
    Unavailable,
}

#[cfg(target_os = "linux")]
static KEY: std::sync::OnceLock<profile_key::ProfileKey> = std::sync::OnceLock::new();

/// Deja listo con que sellar lo del perfil de la carpeta `profile`, que ha de existir. En Linux lee su clave, o la
/// crea si el perfil no ha tenido ninguna; `Err` dice por que no se puede usar, sin haber tocado lo que hubiera. El
/// proceso tiene una clave: tras la primera que vale, las siguientes llamadas no hacen nada. En Windows, nada.
pub fn open(profile: &Path) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if KEY.get().is_none() {
        let key = profile_key::ProfileKey::open(profile).map_err(|why| why.to_string())?;
        let _ = KEY.set(key);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = profile;
    Ok(())
}

pub fn protection() -> Protection {
    #[cfg(target_os = "linux")]
    return if KEY.get().is_some() { Protection::ProfileKey } else { Protection::Unavailable };
    #[cfg(not(target_os = "linux"))]
    Protection::System
}

/// Si se sella. Donde no, quien escribe al momento y vuelve a leer del disco (IndexedDB, Cache Storage, el sistema de
/// archivos privado y los service workers) no lo monta: lo perderia al soltarlo de memoria.
pub fn available() -> bool {
    protection() != Protection::Unavailable
}

/// Sella `plain`. `entropy` es un dato adicional que hara falta para abrirlo (puede estar vacio).
pub fn protect(plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
    #[cfg(target_os = "linux")]
    return KEY.get().ok_or(CryptoError::UNAVAILABLE)?.seal(plain, entropy);
    #[cfg(not(target_os = "linux"))]
    sillar_sys::crypto::protect(plain, entropy)
}

/// Abre lo que sello [`protect`]; error si se ha alterado, la entropia es otra o no esta la clave con la que se sello.
pub fn unprotect(data: &[u8], entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
    #[cfg(target_os = "linux")]
    return KEY.get().ok_or(CryptoError::UNAVAILABLE)?.unseal(data, entropy);
    #[cfg(not(target_os = "linux"))]
    sillar_sys::crypto::unprotect(data, entropy)
}
