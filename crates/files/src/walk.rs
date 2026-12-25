//! Lo que se sabe de cada archivo elegido, y el recorrido de una carpeta elegida.

use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Archivos como mucho de una eleccion.
pub const MAX_FILES: usize = 20_000;
/// Niveles de subcarpetas que se recorren.
pub const MAX_DEPTH: usize = 32;

/// El archivo del disco tal como estaba al elegirlo. No sale del proceso navegador.
#[derive(Debug)]
pub struct Source {
    pub path: PathBuf,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Con que se lee si en disco no esta tal cual; `size` es entonces lo que da.
    pub content: Option<Arc<dyn Content>>,
}

/// El mismo archivo sin cambios.
impl PartialEq for Source {
    fn eq(&self, other: &Source) -> bool {
        (&self.path, self.size, self.modified) == (&other.path, other.size, other.modified)
    }
}

/// El contenido de un archivo guardado de otra forma (los de un origen van cifrados).
pub trait Content: std::fmt::Debug + Send + Sync {
    /// Un lector desde `offset`. `None`, o un error al leer: ya no es el mismo.
    fn open(&self, offset: u64) -> Option<Box<dyn std::io::Read + Send>>;
    /// Si aun es el mismo, sin abrirlo.
    fn unchanged(&self) -> bool;
}

/// Un archivo elegido: lo que la pagina puede saber de el, y su origen.
#[derive(Clone, Debug)]
pub struct Chosen {
    pub source: Arc<Source>,
    pub name: String,
    /// En una carpeta elegida, su ruta desde ella (`carpeta/sub/archivo`, con `/`); si no, vacia.
    pub relative: String,
}

impl Chosen {
    /// Milisegundos desde 1970, como `File.lastModified`.
    pub fn modified_ms(&self) -> f64 {
        let since = self.source.modified.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        since.map_or(0.0, |d| d.as_millis() as f64)
    }

    pub fn mime(&self) -> &'static str {
        crate::mime(&self.name)
    }
}

fn chosen(path: PathBuf, meta: &Metadata, relative: String) -> Option<Chosen> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let source = Source { size: meta.len(), modified: meta.modified().ok(), path, content: None };
    Some(Chosen { source: Arc::new(source), name, relative })
}

/// El archivo que el usuario eligio; `None` si ya no esta o no es un archivo. Un enlace se sigue:
/// lo eligio el.
pub fn describe(path: &Path) -> Option<Chosen> {
    let meta = std::fs::metadata(path).ok()?;
    meta.is_file().then(|| chosen(path.to_path_buf(), &meta, String::new())).flatten()
}

/// Los archivos de una carpeta elegida y de sus subcarpetas, por orden de nombre. Dentro no se
/// sigue ningun enlace ni union: nada sale de la carpeta. `None` si se cancelo, si no se puede
/// leer la carpeta o si pasan de [`MAX_FILES`].
pub fn folder(root: &Path, cancelled: &AtomicBool) -> Option<Vec<Chosen>> {
    let base = root.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let mut out = Vec::new();
    let mut open = vec![(root.to_path_buf(), base, 0)];
    while let Some((dir, relative, depth)) = open.pop() {
        if cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) if depth == 0 => return None,
            Err(_) => continue,
        };
        let mut found: Vec<_> = entries.flatten().collect();
        found.sort_by_key(std::fs::DirEntry::file_name);
        let mut folders = Vec::new();
        for entry in found {
            // Los metadatos de la entrada son los del enlace, no los de su destino.
            let Ok(meta) = entry.metadata() else { continue };
            let inside = format!("{relative}/{}", entry.file_name().to_string_lossy());
            if meta.is_dir() && depth < MAX_DEPTH {
                folders.push((entry.path(), inside, depth + 1));
            } else if meta.is_file() {
                if out.len() == MAX_FILES {
                    return None;
                }
                out.extend(chosen(entry.path(), &meta, inside));
            }
        }
        // Se sacan por el final: en orden.
        open.extend(folders.into_iter().rev());
    }
    Some(out)
}
