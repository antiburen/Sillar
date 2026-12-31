//! Windows: las llamadas de siempre, con la carpeta abierta mientras duran (nadie la renombra ni la
//! borra) y mirando donde esta lo que se abrio.

use super::Pinned;
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::path::{Path, PathBuf};

/// El ultimo tramo, si es un enlace, se abre el y no su destino.
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
/// Para abrir una carpeta.
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
/// Se deja leer y escribir a los demas, no borrar ni renombrar.
const FILE_SHARE_READ_WRITE: u32 = 0x1 | 0x2;
/// Lo mas largo que es una ruta, en unidades UTF-16.
const MAX_PATH_UNITS: usize = 32_768;

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetFinalPathNameByHandleW(file: RawHandle, path: *mut u16, units: u32, flags: u32) -> u32;
}

/// Donde esta lo abierto, con la forma de [`std::fs::canonicalize`], que llama a lo mismo.
fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut units = vec![0u16; 512];
    loop {
        // SAFETY: el descriptor vive mientras `file` y `units` tiene las unidades que se dicen.
        let n = unsafe { GetFinalPathNameByHandleW(file.as_raw_handle(), units.as_mut_ptr(), units.len() as u32, 0) } as usize;
        match n {
            0 => return Err(io::Error::last_os_error()),
            n if n < units.len() => return Ok(std::ffi::OsString::from_wide(&units[..n]).into()),
            // No cabia: `n` es lo que hace falta.
            n if n < MAX_PATH_UNITS && units.len() <= n => units.resize(n + 1, 0),
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
    }
}

pub(super) fn open(path: &Path) -> io::Result<File> {
    File::open(path)
}

/// Windows no tiene como negarse a seguir los enlaces de en medio al abrir: se abre y, con el archivo
/// ya en la mano, ha de estar justo en `path`. Uno que sea un enlace o una union no se sigue.
pub(super) fn open_resolved(path: &Path) -> io::Result<File> {
    let mut file = File::options().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path)?;
    let mut meta = file.metadata()?;
    // Uno de la nube (no es un enlace) se abre como siempre, para que se descargue.
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 && !meta.file_type().is_symlink() {
        file = File::open(path)?;
        meta = file.metadata()?;
    }
    if !meta.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "no es un archivo"));
    }
    is_at(&file, path)?;
    Ok(file)
}

/// Lo abierto ha de estar justo en `path`.
pub(super) fn is_at(file: &File, path: &Path) -> io::Result<()> {
    if final_path(file)?.as_os_str() != path.as_os_str() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "no es el archivo que se comprobo"));
    }
    Ok(())
}

/// Mientras la carpeta este abierta sin compartir el borrado, ni ella ni las de encima se pueden
/// renombrar ni cambiar por una union; al abrirla se mira que sea la de `path`.
pub(super) fn pin(path: &Path) -> io::Result<Pinned> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let folder = File::options().read(true).share_mode(FILE_SHARE_READ_WRITE).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(parent)?;
    is_at(&folder, parent)?;
    Ok(Pinned { path: path.to_path_buf(), _folder: Some(folder) })
}

pub(super) fn symlink_dir(target: &Path, link: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_dir(target, link)
}
