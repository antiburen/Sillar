//! Abrir y tocar una ruta ya resuelta y comprobada sin que un enlace puesto despues la lleve a
//! otro sitio.
//!
//! En Linux el nucleo lo garantiza (`openat2` con `RESOLVE_NO_SYMLINKS`): si algun tramo es ahora
//! un enlace, falla. En Windows, [`open_resolved`] mira donde esta lo que abrio; lo demas son las
//! llamadas de siempre, que si los siguen: quien las usa vuelve a mirar la ruta justo antes.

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

/// Abre para leer el archivo de la ruta `path`, entera y sin enlaces ni `..`.
pub fn open(path: &Path) -> io::Result<File> {
    os::open(path)
}

/// [`open`] de una ruta resuelta (la que da [`std::fs::canonicalize`]): si ya no es esa la de lo que
/// se abre, falla, tambien en Windows. Una que se escriba de otra forma (mayusculas, nombre corto)
/// no vale.
pub fn open_resolved(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    {
        os::open_resolved(path)
    }
    #[cfg(target_os = "linux")]
    {
        os::open(path)
    }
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

    /// Una carpeta del camino que pasa a ser un enlace (en Windows, una union, que no pide permiso)
    /// entre comprobar la ruta y abrirla: no se lee lo de fuera.
    #[test]
    fn a_folder_swapped_for_a_link_after_the_check_is_not_read() {
        let d = folder("cambiada");
        std::fs::create_dir_all(d.join("fuera")).unwrap();
        std::fs::write(d.join("fuera").join("a"), b"secreto").unwrap();
        let checked = d.join("dentro").join("a");
        std::fs::write(&checked, b"a").unwrap();
        assert!(open_resolved(&checked).is_ok());
        std::fs::rename(d.join("dentro"), d.join("apartada")).unwrap();
        #[cfg(windows)]
        {
            let plain = |p: &Path| p.to_string_lossy().trim_start_matches("\\\\?\\").to_string();
            let args = ["/c", "mklink", "/J", &plain(&d.join("dentro")), &plain(&d.join("fuera"))];
            #[allow(clippy::disallowed_methods, reason = "prueba: mklink crea la union; no hay renderer que herede nada")]
            let made = std::process::Command::new("cmd").args(args).output().unwrap();
            assert!(made.status.success());
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(d.join("fuera"), d.join("dentro")).unwrap();
        assert_eq!(std::fs::read(&checked).unwrap(), b"secreto", "el enlace lleva fuera");
        assert!(open_resolved(&checked).is_err());
        #[cfg(windows)]
        std::fs::remove_dir(d.join("dentro")).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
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
