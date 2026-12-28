//! La clave del perfil en las pruebas, que comparten proceso: en Linux un proceso tiene una sola, la
//! del primer perfil que abre. En Windows no hay clave que abrir y las dos funciones no hacen nada.

#![allow(dead_code)]

use std::path::Path;

/// Para las que abren los almacenes de un perfil sin abrir el perfil: como hace `Profile::open`, deja
/// con que sellar.
pub fn open() {
    #[cfg(target_os = "linux")]
    first();
}

/// Da a `profile`, antes de usarlo, la clave que ya tiene este proceso: asi un navegador lanzado desde
/// la prueba lee lo que esta escribio, y al reves.
pub fn give(profile: &Path) {
    #[cfg(not(target_os = "linux"))]
    let _ = profile;
    #[cfg(target_os = "linux")]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        sillar_sys::system::create_private_dir_all(&profile.join("llave")).unwrap();
        for (name, data) in first() {
            let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(profile.join(name)).unwrap();
            file.write_all(data).unwrap();
        }
    }
}

/// Abre la clave de este proceso la primera vez y devuelve sus archivos, para `give`.
#[cfg(target_os = "linux")]
fn first() -> &'static [(&'static str, Vec<u8>)] {
    static FILES: std::sync::OnceLock<Vec<(&str, Vec<u8>)>> = std::sync::OnceLock::new();
    FILES.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("sillar-pruebas-llave-{}", std::process::id()));
        sillar_sys::system::create_private_dir_all(&dir).unwrap();
        sillar_crypto::seal::open(&dir).unwrap();
        let files = ["llave/clave", "llave.marca"].map(|name| (name, std::fs::read(dir.join(name)).unwrap()));
        // La clave ya esta en memoria.
        std::fs::remove_dir_all(&dir).unwrap();
        files.into()
    })
}
