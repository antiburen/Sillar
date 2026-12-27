//! Linux: `openat2` sin enlaces (nucleo 5.6 o posterior; en uno anterior falla). La carpeta fijada
//! se nombra por su descriptor en `/proc/self/fd`, que sigue siendo ella aunque su ruta cambie.

use super::Pinned;
use sillar_sys_ffi::linux as libc;
use std::ffi::{CString, c_long};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

fn openat2(path: &Path, flags: u64) -> io::Result<File> {
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let how = libc::open_how { flags: flags | libc::O_CLOEXEC, mode: 0, resolve: libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_MAGICLINKS };
    let size = size_of::<libc::open_how>();
    // SAFETY: `path` termina en NUL; `how` vive durante la llamada y `size` es su tamano.
    let fd = unsafe { libc::syscall(libc::SYS_OPENAT2, libc::AT_FDCWD as c_long, path.as_ptr(), &raw const how, size) };
    let fd = i32::try_from(fd).ok().filter(|&fd| fd >= 0).ok_or_else(io::Error::last_os_error)?;
    // SAFETY: descriptor recien abierto, de nadie mas.
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
}

/// Solo un archivo: sin `O_NONBLOCK`, una tuberia puesta en su sitio dejaria esperando.
pub(super) fn open(path: &Path) -> io::Result<File> {
    let file = openat2(path, libc::O_RDONLY | libc::O_NONBLOCK)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "no es un archivo"));
    }
    Ok(file)
}

pub(super) fn pin(path: &Path) -> io::Result<Pinned> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "ruta sin carpeta o sin nombre"));
    };
    let folder = openat2(parent, libc::O_PATH)?;
    let path = PathBuf::from(format!("/proc/self/fd/{}", folder.as_raw_fd())).join(name);
    Ok(Pinned { path, _folder: Some(folder) })
}

pub(super) fn symlink_dir(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(test)]
mod tests {
    use super::super::{open, pin};
    use std::os::unix::fs::symlink;

    #[test]
    fn a_link_anywhere_on_the_way_is_not_followed() {
        let d = std::env::temp_dir().join(format!("sillar-sys-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("elegida/sub")).unwrap();
        std::fs::create_dir_all(d.join("vetada")).unwrap();
        let d = std::fs::canonicalize(&d).unwrap();
        std::fs::write(d.join("vetada/clave"), b"secreto").unwrap();
        std::fs::write(d.join("elegida/sub/a"), b"a").unwrap();
        symlink(d.join("vetada/clave"), d.join("elegida/enlace")).unwrap();
        assert!(open(&d.join("elegida/enlace")).is_err(), "el ultimo tramo");
        // Lo comprobado cambia por un enlace antes de usarlo.
        let held = pin(&d.join("elegida/sub/a")).unwrap();
        std::fs::rename(d.join("elegida/sub"), d.join("apartada")).unwrap();
        symlink(d.join("vetada"), d.join("elegida/sub")).unwrap();
        assert!(open(&d.join("elegida/sub/clave")).is_err() && pin(&d.join("elegida/sub/clave")).is_err(), "uno de en medio");
        // Lo ya fijado sigue siendo la carpeta que se comprobo.
        std::fs::write(&held, b"nuevo").unwrap();
        assert_eq!(std::fs::read(d.join("apartada/a")).unwrap(), b"nuevo");
        assert!(!d.join("vetada/a").exists());
        assert!(open(&d.join("elegida")).is_err() && pin(std::path::Path::new("/")).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
