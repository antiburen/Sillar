//! Archivos sin seguir enlaces ni uniones.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// `ERROR_SHARING_VIOLATION`.
const IN_USE: i32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Missing,
    File,
    Folder,
    /// Enlace simbolico o union: lo que hay al otro lado no es nuestro.
    Link,
}

pub(crate) fn kind(path: &Path) -> io::Result<Kind> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Ok(Kind::Link),
        Ok(m) if m.is_dir() => Ok(Kind::Folder),
        Ok(_) => Ok(Kind::File),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Kind::Missing),
        Err(e) => Err(e),
    }
}

/// Falla si `path` es un enlace o una union, o no es lo que se espera (que falte vale).
pub(crate) fn expect(path: &Path, wanted: Kind) -> io::Result<Kind> {
    let found = kind(path)?;
    if found == wanted || found == Kind::Missing {
        return Ok(found);
    }
    Err(io::Error::other(format!("{}: unexpected link, folder or file", path.display())))
}

/// Si algun proceso lo tiene abierto sin dejar escribir (un programa en marcha, por ejemplo).
pub(crate) fn locked(path: &Path) -> bool {
    let opened = OpenOptions::new().write(true).share_mode(7).open(path);
    opened.err().is_some_and(|e| e.raw_os_error() == Some(IN_USE))
}

/// La ruta de al lado donde se prepara `path`.
pub(crate) fn staged(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".new");
    PathBuf::from(name)
}

/// Deja `data` preparado junto a `path`, ya en disco y releido.
pub(crate) fn stage(path: &Path, data: &[u8]) -> io::Result<PathBuf> {
    expect(path, Kind::File)?;
    let new = staged(path);
    if expect(&new, Kind::File)? == Kind::File {
        fs::remove_file(&new)?;
    }
    let written = OpenOptions::new().write(true).create_new(true).open(&new).and_then(|mut f| {
        f.write_all(data)?;
        f.sync_all()
    });
    let same = written.and_then(|()| if fs::read(&new)? == data { Ok(()) } else { Err(io::Error::other("the copy does not match")) });
    match same {
        Ok(()) => Ok(new),
        Err(e) => {
            let _ = fs::remove_file(&new);
            Err(e)
        }
    }
}

/// Escribe `path` entero o lo deja como estaba.
pub(crate) fn write_whole(path: &Path, data: &[u8]) -> io::Result<()> {
    let new = stage(path, data)?;
    fs::rename(&new, path).inspect_err(|_| {
        let _ = fs::remove_file(&new);
    })
}

/// El contenido de un archivo normal de como mucho `max` bytes.
pub(crate) fn read_small(path: &Path, max: u64) -> Option<Vec<u8>> {
    if kind(path).ok()? != Kind::File {
        return None;
    }
    let mut out = Vec::new();
    File::open(path).ok()?.take(max + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= max).then_some(out)
}

/// Borra la carpeta `dir` y lo que tiene, menos lo que `keep` diga de su primer nivel. Un enlace o una
/// union se quita sin tocar lo que hay al otro lado.
pub(crate) fn remove_tree(dir: &Path, keep: &dyn Fn(&Path) -> bool) -> io::Result<()> {
    expect(dir, Kind::Folder)?;
    // Sin recursion: (carpeta, si ya se ha vaciado).
    let mut pending = vec![(dir.to_path_buf(), false)];
    let mut kept = false;
    while let Some((folder, emptied)) = pending.pop() {
        if emptied {
            if !(kept && folder == dir) {
                fs::remove_dir(&folder)?;
            }
            continue;
        }
        pending.push((folder.clone(), true));
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let (path, t) = (entry.path(), entry.file_type()?);
            if folder == dir && keep(&path) {
                kept = true;
            } else if t.is_symlink() {
                // La de una carpeta se quita como carpeta; la de un archivo, como archivo.
                fs::remove_dir(&path).or_else(|_| fs::remove_file(&path))?;
            } else if t.is_dir() {
                pending.push((path, false));
            } else {
                fs::remove_file(&path)?;
            }
        }
    }
    Ok(())
}
