//! Los nombres que una pagina puede pedir y como se recorre una carpeta elegida.

use crate::places::{Key, Places};
use std::path::{Path, PathBuf};

/// Nombres por debajo de lo elegido, como mucho.
pub const MAX_DEPTH: usize = 64;
/// Entradas de una carpeta que se listan, como mucho.
pub const MAX_LISTED: usize = 100_000;
/// Unidades UTF-16 de un nombre en NTFS.
const MAX_NAME: usize = 255;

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
    /// No se puede leer.
    NotReadable,
}

/// Una entrada de una carpeta.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub directory: bool,
}

/// Si `name` puede ser el nombre de una entrada pedida por una pagina.
pub fn valid_name(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." || name.ends_with(['.', ' ']) || name.encode_utf16().count() > MAX_NAME {
        return false;
    }
    if name.chars().any(|c| c < ' ' || matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')) {
        return false;
    }
    !reserved(name)
}

/// Los nombres de dispositivo de Windows, con o sin extension.
fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end_matches(' ').to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let port = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"));
    port.is_some_and(|n| {
        let mut c = n.chars();
        matches!((c.next(), c.next()), (Some('1'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None))
    })
}

/// Los nombres de `inner` por debajo de `base` (vacios si son la misma), dos rutas resueltas;
/// `None` si no esta dentro. Sin distinguir mayusculas, como el disco.
pub fn relative(base: &Path, inner: &Path) -> Option<Vec<String>> {
    let (b, i) = (Key::new(base).ok()?, Key::new(inner).ok()?);
    if !i.within(&b) {
        return None;
    }
    let names: Vec<_> = inner.components().filter(|c| matches!(c, std::path::Component::Normal(_))).collect();
    Some(names[b.names.len()..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect())
}

impl Places {
    /// La ruta de la entrada `names` por debajo de `root` (lo que dio [`Places::pick`]), que ha de
    /// ser una carpeta o un archivo segun `directory`. Ningun tramo puede ser un enlace.
    pub fn resolve(&self, root: &Path, names: &[String], directory: bool) -> Result<PathBuf, WalkError> {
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
        if !Key::new(root).is_ok_and(|r| key.within(&r)) {
            return Err(WalkError::NotFound);
        }
        self.allows(&key).map_err(|_| WalkError::Refused)?;
        match (directory, meta.is_dir(), meta.is_file()) {
            (true, true, _) | (false, _, true) => Ok(path),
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
        for entry in std::fs::read_dir(dir).map_err(|_| WalkError::NotReadable)?.flatten() {
            if out.len() >= MAX_LISTED {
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
                out.push(Entry { name, directory: meta.is_dir() });
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }
}
