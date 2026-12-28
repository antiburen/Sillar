//! Como se recorre una carpeta elegida y lo que se puede cambiar en ella.

use crate::names::valid_name;
use crate::places::{Key, Places, Refusal, inside, posix};
use crate::vcs;
use std::path::{Component, Path, PathBuf};

/// Nombres por debajo de lo elegido, como mucho.
pub const MAX_DEPTH: usize = 64;
/// Entradas de una carpeta que se listan (o se borran de una vez), como mucho.
pub const MAX_LISTED: usize = 100_000;
/// Bytes de nombres que se listan de una carpeta, como mucho.
const MAX_LISTED_BYTES: usize = 8 << 20;

/// Por que no se llega a una entrada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WalkError {
    /// No esta (o es un enlace, que no se sigue).
    NotFound,
    /// Es un archivo y se pidio una carpeta, o al reves.
    TypeMismatch,
    /// Es de un sitio vetado.
    Refused,
    /// El nombre no vale.
    Name,
    /// Una carpeta con algo dentro, sin pedir borrarlo todo.
    NotEmpty,
    /// No se puede leer.
    NotReadable,
}

/// Una entrada de una carpeta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub directory: bool,
    /// De un archivo: lo que mide y cuando cambio (ms desde 1970).
    pub size: u64,
    pub modified: u64,
}

/// Los nombres de `inner` por debajo de `base` (vacios si son la misma), dos rutas resueltas;
/// `None` si no esta dentro. Como el disco: sin distinguir mayusculas en Windows. En Unix, `None`
/// tambien si alguno no es texto: cambiado por otro que si lo sea nombraria otro archivo.
pub fn relative(base: &Path, inner: &Path) -> Option<Vec<String>> {
    if !inside(inner, base) {
        return None;
    }
    let depth = |p: &Path| p.components().filter(|c| matches!(c, Component::Normal(_))).count();
    let names = inner.components().filter(|c| matches!(c, Component::Normal(_))).skip(depth(base));
    names
        .map(|c| match c.as_os_str().to_str() {
            Some(name) => Some(name.to_string()),
            None => (!posix()).then(|| c.as_os_str().to_string_lossy().into_owned()),
        })
        .collect()
}

impl Places {
    /// La ruta de la entrada `names` por debajo de `root` (lo que dio [`Places::pick`]), que ha de
    /// ser una carpeta o un archivo segun `directory`. Ningun tramo puede ser un enlace.
    pub fn resolve(&self, root: &Path, names: &[String], directory: bool) -> Result<PathBuf, WalkError> {
        self.walk(root, names, directory, |key| self.allows(key).is_ok()).map(|(path, _)| path)
    }

    /// [`Places::resolve`] con los vetos que diga `allows`: la ruta y la resuelta.
    pub(crate) fn walk(&self, root: &Path, names: &[String], directory: bool, allows: impl Fn(&Key) -> bool) -> Result<(PathBuf, PathBuf), WalkError> {
        if names.len() > MAX_DEPTH {
            return Err(WalkError::NotFound);
        }
        if !names.iter().all(|n| valid_name(n)) {
            return Err(WalkError::Name);
        }
        let mut path = root.to_path_buf();
        let mut meta = std::fs::symlink_metadata(&path).map_err(|_| WalkError::NotFound)?;
        for name in names {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(WalkError::NotFound);
            }
            path.push(name);
            meta = std::fs::symlink_metadata(&path).map_err(|_| WalkError::NotFound)?;
        }
        if meta.file_type().is_symlink() {
            return Err(WalkError::NotFound);
        }
        // Resuelta, con los nombres largos: un nombre corto no esquiva el veto.
        let real = std::fs::canonicalize(&path).map_err(|_| WalkError::NotReadable)?;
        let key = Key::new(&real).map_err(|_| WalkError::Refused)?;
        // Donde los nombres distinguen mayusculas, sin enlaces es la misma ruta, letra por letra.
        if !inside(&real, root) || (posix() && real != path) {
            return Err(WalkError::NotFound);
        }
        if !allows(&key) {
            return Err(WalkError::Refused);
        }
        match (directory, meta.is_dir(), meta.is_file()) {
            (true, true, _) | (false, _, true) => Ok((path, real)),
            (_, false, false) => Err(WalkError::NotFound),
            _ => Err(WalkError::TypeMismatch),
        }
    }

    /// Las entradas de la carpeta `dir` (lo que dio [`Places::resolve`]), por nombre: sin enlaces,
    /// sin lo vetado y sin los nombres que luego no se podrian pedir.
    pub fn list(&self, dir: &Path) -> Result<Vec<Entry>, WalkError> {
        let base = std::fs::canonicalize(dir).map_err(|_| WalkError::NotFound)?;
        let base = Key::new(&base).map_err(|_| WalkError::Refused)?;
        let mut out = Vec::new();
        let mut bytes = 0;
        for entry in std::fs::read_dir(dir).map_err(|_| WalkError::NotReadable)?.flatten() {
            if out.len() >= MAX_LISTED || bytes >= MAX_LISTED_BYTES {
                break;
            }
            // Los metadatos de la entrada son los del enlace, no los de su destino.
            let Ok(meta) = entry.metadata() else { continue };
            if meta.file_type().is_symlink() || !(meta.is_dir() || meta.is_file()) {
                continue;
            }
            let Ok(name) = entry.file_name().into_string() else { continue };
            let mut key = base.clone();
            key.names.push(name.to_lowercase());
            if valid_name(&name) && self.allows(&key).is_ok() {
                bytes += name.len();
                let size = if meta.is_dir() { 0 } else { meta.len() };
                let since = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                let modified = since.filter(|_| !meta.is_dir()).map_or(0, |d| d.as_millis() as u64);
                out.push(Entry { name, directory: meta.is_dir(), size, modified });
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// Donde crear (o lo que ya hay) con nombre `name` dentro de `dir` (lo que dio
    /// [`Places::resolve`]), si se puede escribir.
    pub fn child(&self, dir: &Path, name: &str, directory: bool) -> Result<PathBuf, WalkError> {
        if !valid_name(name) {
            return Err(WalkError::Name);
        }
        let path = std::fs::canonicalize(dir).map_err(|_| WalkError::NotFound)?.join(name);
        match std::fs::symlink_metadata(&path) {
            // Un enlace no se sigue ni se sustituye.
            Ok(m) if m.file_type().is_symlink() => return Err(WalkError::NotFound),
            Ok(m) if m.is_dir() != directory => return Err(WalkError::TypeMismatch),
            _ => {}
        }
        // Lo que ya esta, con su nombre largo: uno corto no esquiva el veto.
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        self.writable(&path, directory).map_err(|r| if r == Refusal::FileType { WalkError::Name } else { WalkError::Refused })?;
        Ok(path)
    }

    /// Si se puede borrar la entrada `path` (lo que dio [`Places::child`]); una carpeta con algo
    /// dentro solo con `recursive`, y ni ella ni nada de dentro puede estar vetado.
    pub fn removable(&self, path: &Path, recursive: bool) -> Result<(), WalkError> {
        let meta = std::fs::symlink_metadata(path).map_err(|_| WalkError::NotFound)?;
        if !meta.is_dir() {
            return Ok(());
        }
        let mut left = vec![path.to_path_buf()];
        let mut seen = 0;
        while let Some(dir) = left.pop() {
            for entry in std::fs::read_dir(&dir).map_err(|_| WalkError::NotReadable)? {
                if !recursive {
                    return Err(WalkError::NotEmpty);
                }
                let entry = entry.map_err(|_| WalkError::NotReadable)?;
                // Los del enlace, no los de su destino: se borra el enlace sin seguirlo.
                let meta = entry.metadata().map_err(|_| WalkError::NotReadable)?;
                let directory = meta.is_dir() && !meta.file_type().is_symlink();
                let key = Key::new(&entry.path()).map_err(|_| WalkError::Refused)?;
                seen += 1;
                if seen > MAX_LISTED || self.allows(&key).is_err() || vcs::protected(&key.names, directory) {
                    return Err(WalkError::Refused);
                }
                if directory {
                    left.push(entry.path());
                }
            }
        }
        Ok(())
    }
}
