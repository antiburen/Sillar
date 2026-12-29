//! Perfil del navegador: carpeta y archivos del perfil cifrados, `localStorage` particionado,
//! contrasenas y direcciones guardadas, decisiones de permisos, descargas e idioma de la interfaz. Solo lo usa el broker.
//!
//! Interno del navegador: `sillar` reexporta cada modulo con su nombre de siempre
//! (`sillar::profile`, `sillar::storage`...).
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

pub mod dates;
pub mod downloads;
pub mod form_privacy;
pub mod locale;
pub mod passwords;
pub mod pending;
pub mod permission_policy;
pub mod profile;
pub mod storage;

/// Para las pruebas que sellan sin pasar por `Profile::open`: en Linux hace falta la clave de algun perfil. En Windows
/// no hace nada.
#[cfg(test)]
pub(crate) fn seal_for_tests() {
    static OPEN: std::sync::Once = std::sync::Once::new();
    OPEN.call_once(|| {
        let dir = std::env::temp_dir().join(format!("sillar-profile-llave-{}", std::process::id()));
        sillar_sys::system::create_private_dir_all(&dir).unwrap();
        sillar_crypto::seal::open(&dir).unwrap();
        // La clave ya esta en memoria.
        let _ = std::fs::remove_dir_all(&dir);
    });
}
