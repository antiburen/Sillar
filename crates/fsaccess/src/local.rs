//! Lo que puede leer un documento del disco (`file:`): la carpeta del que abrio el usuario y lo que
//! cuelga de ella, y de ahi solo lo que se usa como lo que se pide.
//!
//! Chrome deja leer todo el disco. Aqui no: un archivo que llega a las descargas no debe poder
//! tirar de otros. La carpeta se resuelve una vez ([`Places::local_folder`]) y cada archivo se busca
//! debajo de ella como lo elegido con los selectores ([`Places::local_file`]): sin salir, sin seguir
//! enlaces ni uniones, con sus nombres largos y sin los sitios vetados.

use crate::places::{Key, Places, Refusal};
use crate::walk::{WalkError, relative};
use std::path::{Path, PathBuf};

/// La carpeta de un documento del disco.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// Resuelta.
    pub root: PathBuf,
    /// Vale lo que cuelga de ella, no solo sus archivos. No en la raiz de una unidad ni en la carpeta
    /// del usuario (o una que la contenga): debajo esta todo.
    pub deep: bool,
    /// Esta dentro de la carpeta temporal del usuario (un comprimido abierto desde el explorador): los
    /// vetos que la contienen (`AppData`) no cuentan para ella.
    pub lent: bool,
}

/// Para que se pide un archivo: decide de que extensiones puede ser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Una navegacion (la pestana, un marco).
    Document,
    Script,
    Style,
    Image,
    Font,
    Media,
}

const SCRIPT: &[&str] = &["js", "mjs"];
const STYLE: &[&str] = &["css"];
const IMAGE: &[&str] = &["avif", "bmp", "gif", "ico", "jfif", "jpeg", "jpg", "png", "svg", "webp"];
const FONT: &[&str] = &["otf", "ttf", "woff", "woff2"];
const MEDIA: &[&str] = &["aac", "flac", "m4a", "m4v", "mov", "mp3", "mp4", "oga", "ogg", "ogv", "opus", "wav", "webm"];
/// Ademas de imagenes y medios, lo que una pestana o un marco ensenan.
const PAGE: &[&str] = &["css", "csv", "htm", "html", "js", "json", "log", "md", "mjs", "pdf", "shtml", "svg", "text", "txt", "xht", "xhtml", "xml"];

impl Kind {
    fn takes(self, extension: &str) -> bool {
        let lists: &[&[&str]] = match self {
            Kind::Document => &[PAGE, IMAGE, MEDIA],
            Kind::Script => &[SCRIPT],
            Kind::Style => &[STYLE],
            Kind::Image => &[IMAGE],
            Kind::Font => &[FONT],
            Kind::Media => &[MEDIA],
        };
        lists.iter().any(|l| l.iter().any(|e| e.eq_ignore_ascii_case(extension)))
    }
}

impl Places {
    /// La carpeta `folder`, la de un documento que abrio el usuario, si puede dar algo.
    pub fn local_folder(&self, folder: &Path) -> Result<Folder, Refusal> {
        // Antes de resolverla: una ruta de red no se toca.
        Key::new(folder)?;
        let root = std::fs::canonicalize(folder).map_err(|_| Refusal::NotFound)?;
        // Una unidad de red con letra se resuelve a una ruta de red.
        let key = Key::new(&root)?;
        let lent = self.lent(&key);
        self.allows_lent(&key, lent)?;
        let deep = !key.names.is_empty() && !self.home_within(&key);
        Ok(Folder { root, deep, lent })
    }

    /// El archivo (con `directory`, la carpeta de un listado) que un documento de `folder` pide como
    /// `path`. `shown` es esa carpeta como la nombra la URL del documento: lo de fuera se rechaza
    /// por el nombre, sin tocar el disco.
    pub fn local_file(&self, folder: &Folder, shown: &Path, path: &Path, kind: Kind, directory: bool) -> Result<PathBuf, WalkError> {
        let names = relative(shown, path).ok_or(WalkError::Refused)?;
        if !folder.deep && names.len() > usize::from(!directory) {
            return Err(WalkError::Refused);
        }
        if names.is_empty() && !directory {
            return Err(WalkError::TypeMismatch);
        }
        let (path, real) = self.walk(&folder.root, &names, directory, |key| self.allows_lent(key, folder.lent).is_ok())?;
        // La del nombre de verdad: uno corto recorta la extension (`datos.jsonx` es `DATOS~1.JSO`).
        if !directory && !real.extension().and_then(|e| e.to_str()).is_some_and(|e| kind.takes(e)) {
            return Err(WalkError::Refused);
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests;
