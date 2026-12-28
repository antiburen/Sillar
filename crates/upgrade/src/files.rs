//! Archivos sin seguir enlaces ni uniones.

use sillar_update::Sha256;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const SHARE_READ: u32 = 1;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const DELETE_ON_CLOSE: u32 = 0x0400_0000;
const REPARSE_POINT: u32 = 0x400;

fn refused(path: &Path) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, format!("{}: unexpected link, folder or file", path.display()))
}

/// Falla si `dir` o la carpeta de encima (las dos nuestras) no son carpetas de verdad.
pub(crate) fn real_folder(dir: &Path) -> io::Result<()> {
    for path in [dir.parent(), Some(dir)].into_iter().flatten() {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_dir() || meta.file_attributes() & REPARSE_POINT != 0 {
            return Err(refused(path));
        }
    }
    Ok(())
}

/// Abre un archivo de verdad para leerlo. Mientras siga abierto nadie lo escribe, borra ni renombra.
pub(crate) fn hold(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new().read(true).share_mode(SHARE_READ).custom_flags(OPEN_REPARSE_POINT).open(path)?;
    check_plain(&file, path)?;
    Ok(file)
}

/// Un cerrojo que tambien vale entre sesiones de Windows: un archivo que solo uno puede tener abierto y
/// que se borra al cerrarse, tambien si el proceso muere.
pub(crate) fn exclusive(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).custom_flags(DELETE_ON_CLOSE | OPEN_REPARSE_POINT).open(path)
}

pub(crate) fn check_plain(file: &File, path: &Path) -> io::Result<()> {
    let meta = file.metadata()?;
    if meta.is_file() && meta.file_attributes() & REPARSE_POINT == 0 { Ok(()) } else { Err(refused(path)) }
}

/// Lo de `path`, de como mucho `max` bytes; vacio si no esta o no vale.
pub(crate) fn read_small(path: &Path, max: usize) -> Vec<u8> {
    let mut data = Vec::new();
    match hold(path).and_then(|f| f.take(max as u64 + 1).read_to_end(&mut data)) {
        Ok(n) if n <= max => data,
        _ => Vec::new(),
    }
}

/// El SHA-256 de lo abierto, entero.
pub(crate) fn digest(mut file: &File) -> io::Result<[u8; 32]> {
    file.seek(SeekFrom::Start(0))?;
    let (mut hash, mut chunk) = (Sha256::new(), vec![0; 64 << 10]);
    loop {
        match file.read(&mut chunk)? {
            0 => return Ok(hash.finish()),
            n => hash.update(&chunk[..n]),
        }
    }
}

/// Donde se prepara `path`: el nombre que el desinstalador ya quita junto a cada archivo suyo.
pub(crate) fn staged(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".new");
    PathBuf::from(name)
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Copia `from` (como mucho `max` bytes y uno mas, para que se note que sobra) sobre `to`, que queda
/// entero o como estaba: se escribe al lado, en un archivo recien creado, y se renombra. De un enlace
/// puesto en cualquiera de los dos nombres se quita el nombre, sin tocar lo que senala.
pub(crate) fn copy(from: &Path, to: &Path, max: u64) -> io::Result<()> {
    let source = hold(from)?;
    let beside = staged(to);
    remove(&beside)?;
    let written = OpenOptions::new().write(true).create_new(true).open(&beside).and_then(|mut target| {
        io::copy(&mut source.take(max.saturating_add(1)), &mut target)?;
        target.sync_all()
    });
    written.and_then(|()| sillar_sys::system::rename_over(&beside, to)).inspect_err(|_| {
        let _ = remove(&beside);
    })
}
