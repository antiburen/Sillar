//! Abrir y tocar una ruta ya resuelta y comprobada sin que un enlace puesto despues la lleve a
//! otro sitio.
//!
//! En Linux el nucleo lo garantiza (`openat2` con `RESOLVE_NO_SYMLINKS`): si algun tramo es ahora
//! un enlace, falla. En Windows, [`open_resolved`] mira donde esta lo que abrio, y [`pin`] mira
//! donde esta la carpeta y la deja abierta: mientras, no se puede cambiar por un enlace.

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

impl Pinned {
    /// `file`, recien creado en la ruta, esta de verdad en ella (en Linux ya lo da el fijarla).
    pub fn holds(&self, file: &File) -> io::Result<()> {
        #[cfg(windows)]
        {
            os::is_at(file, &self.path)
        }
        #[cfg(target_os = "linux")]
        {
            let _ = file;
            Ok(())
        }
    }
}

/// Fija la carpeta de `path`, que ha de ser una ruta entera sin enlaces ni `..` (en Windows, en la
/// forma que da [`std::fs::canonicalize`]).
pub fn pin(path: &Path) -> io::Result<Pinned> {
    os::pin(path)
}

/// Abre para escribir el temporal de una descarga sin seguir nunca un enlace que haya en su nombre
/// (la carpeta puede ser compartida; los enlaces mas arriba en la ruta son cosa de quien la eligio).
/// Desde cero, lo que hubiera se quita y se crea uno nuevo; al reanudar (`offset`), tiene que ser un
/// archivo corriente y sin otros nombres, y se sigue por ahi.
pub fn open_partial(part: &Path, offset: u64) -> io::Result<File> {
    let mut options = File::options();
    options.write(true);
    if offset == 0 {
        match std::fs::remove_file(part) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => return options.create_new(true).open(part),
        }
    }
    let refused = || io::Error::from(io::ErrorKind::InvalidInput);
    #[cfg(windows)]
    let mut f = {
        // FILE_FLAG_OPEN_REPARSE_POINT: se abre el enlace, no su destino.
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0020_0000);
        options.open(part)?
    };
    #[cfg(unix)]
    let mut f = {
        use std::os::unix::fs::MetadataExt;
        let named = std::fs::symlink_metadata(part)?;
        if !named.is_file() || named.nlink() != 1 {
            return Err(refused());
        }
        let f = options.open(part)?;
        // Lo abierto es lo que se miro: nadie lo ha cambiado entre medias.
        let open = f.metadata()?;
        if (open.dev(), open.ino()) != (named.dev(), named.ino()) {
            return Err(refused());
        }
        f
    };
    if !f.metadata()?.is_file() {
        return Err(refused());
    }
    // Lo que hubiera de mas tras el punto de reanudacion se descarta.
    f.set_len(offset)?;
    io::Seek::seek(&mut f, io::SeekFrom::Start(offset))?;
    Ok(f)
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
    fn a_pinned_folder_is_the_checked_one_and_stays() {
        let d = folder("fijada");
        std::fs::create_dir_all(d.join("fuera")).unwrap();
        let checked = d.join("dentro").join("a");
        let pinned = pin(&checked).unwrap();
        #[cfg(windows)]
        assert!(std::fs::rename(d.join("dentro"), d.join("apartada")).is_err());
        drop(pinned);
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
        assert!(pin(&checked).is_err());
        #[cfg(windows)]
        std::fs::remove_dir(d.join("dentro")).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_partial_file_is_never_reached_through_another_name() {
        let d = folder("parcial");
        let (other, part) = (d.join("otro"), d.join("a.sillardescarga"));
        std::fs::write(&other, b"suyo").unwrap();
        std::fs::hard_link(&other, &part).unwrap();
        #[cfg(unix)]
        {
            assert!(open_partial(&part, 2).is_err());
            std::fs::remove_file(&part).unwrap();
            std::os::unix::fs::symlink(&other, &part).unwrap();
            assert!(open_partial(&part, 2).is_err());
        }
        let write = |offset, data: &[u8]| io::Write::write_all(&mut open_partial(&part, offset).unwrap(), data).unwrap();
        write(0, b"descarga");
        assert_eq!(std::fs::read(&other).unwrap(), b"suyo");
        assert_eq!(std::fs::read(&part).unwrap(), b"descarga");
        // Al reanudar uno corriente se sigue por donde iba.
        write(3, b"ga");
        assert_eq!(std::fs::read(&part).unwrap(), b"desga");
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
        drop((from, to));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
