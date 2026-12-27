//! Sellado de los secretos del perfil con la clave del usuario: DPAPI en Windows.
//!
//! Donde el sistema no lo tiene (Linux, hasta que se decida como guardar la clave del usuario) las dos contestan que no
//! estan: quien las llama no guarda nada antes que guardarlo en claro, y no toca lo que no puede abrir.

pub use sillar_sys::crypto::CryptoError;

/// Si este sistema sella. Donde no, quien escribe al momento y vuelve a leer del disco (IndexedDB, Cache Storage, el
/// sistema de archivos privado y los service workers) no lo monta: lo perderia al soltarlo de memoria.
pub const AVAILABLE: bool = sillar_sys::crypto::SEALS;

/// Sella `plain`. `entropy` es un secreto adicional que hara falta para abrirlo (puede estar vacio).
pub fn protect(plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
    sillar_sys::crypto::protect(plain, entropy)
}

/// Abre lo que sello [`protect`]; error si se ha alterado o la entropia es otra.
pub fn unprotect(data: &[u8], entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
    sillar_sys::crypto::unprotect(data, entropy)
}
