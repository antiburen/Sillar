//! Abrir y tocar una ruta ya resuelta y comprobada sin que un enlace puesto despues la lleve a
//! otro sitio.
//!
//! En Linux el nucleo lo garantiza (`openat2` con `RESOLVE_NO_SYMLINKS`): si algun tramo es ahora
//! un enlace, falla. En Windows son las llamadas de siempre, que si lo siguen: quien las usa vuelve
//! a mirar la ruta justo antes.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;

/// Abre para leer el archivo de la ruta `path`, entera y sin `..`.
pub fn open(path: &Path) -> io::Result<File> {
    os::open(path)
}

/// Una ruta cuya carpeta no cambia mientras viva: sirve para crear, renombrar o borrar en ella.
/// El ultimo tramo no lo cubre (`rename`, `remove_file`, `create_new` y `create_dir` no siguen un
/// enlace puesto en el; para leer esta [`open`]).
#[derive(Debug)]
pub struct Pinned {
    path: PathBuf,
    _folder: Option<File>,
}

impl AsRef<Path> for Pinned {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

/// Fija la carpeta de `path`, que ha de ser una ruta entera sin enlaces ni `..`.
pub fn pin(path: &Path) -> io::Result<Pinned> {
    os::pin(path)
}

/// Crea en `link` un enlace simbolico a la carpeta `target`. En Windows exige permiso para crear
/// enlaces.
pub fn symlink_dir(target: &Path, link: &Path) -> io::Result<()> {
    os::symlink_dir(target, link)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sillar-sys-links-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("dentro")).unwrap();
        std::fs::canonicalize(d).unwrap()
    }

    #[test]
    fn what_has_no_links_is_opened_and_changed() {
        let d = folder("rectas");
        let inner = d.join("dentro");
        std::fs::write(inner.join("a"), b"a").unwrap();
        assert!(open(&inner.join("a")).is_ok());
        assert!(open(&inner.join("no")).is_err());
        let (from, to) = (pin(&inner.join("a")).unwrap(), pin(&inner.join("b")).unwrap());
        std::fs::rename(&from, &to).unwrap();
        assert_eq!(std::fs::read(inner.join("b")).unwrap(), b"a");
        std::fs::remove_file(pin(&inner.join("b")).unwrap()).unwrap();
        assert!(!inner.join("b").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
