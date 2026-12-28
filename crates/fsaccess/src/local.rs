//! Lo que puede leer un documento del disco (`file:`): la carpeta del que abrio el usuario y lo que
//! cuelga de ella, y de ahi solo lo que se usa como lo que se pide.
//!
//! Chrome deja leer todo el disco. Aqui, de entrada, no: un archivo que llega a las descargas no
//! debe poder tirar de otros. La carpeta se resuelve una vez ([`Places::folder_of`]) y cada archivo
//! se busca debajo de ella como lo elegido con los selectores ([`Places::local_file`]): sin salir,
//! sin seguir enlaces ni uniones, con sus nombres largos y sin los sitios vetados.
//!
//! El usuario puede pedir en ajustes que lean todo el disco ([`Places::disk_file`]): entonces solo
//! se vetan las rutas de red, los dispositivos y flujos y los datos del navegador.

use crate::places::{Key, Places, Refusal};
use crate::walk::{WalkError, relative};
use std::fmt::Write;
use std::path::{Component, Path, PathBuf, Prefix};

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
        let found = self.folder_of(folder)?;
        self.allows_lent(&Key::new(&found.root)?, found.lent)?;
        Ok(found)
    }

    /// Como [`Places::local_folder`], sin los vetos de sitios: solo falla si no esta, o si es de red
    /// o de dispositivo. Los vetos se miran al pedir cada archivo.
    pub fn folder_of(&self, folder: &Path) -> Result<Folder, Refusal> {
        // Antes de resolverla: una ruta de red no se toca.
        Key::new(folder)?;
        let root = std::fs::canonicalize(folder).map_err(|_| Refusal::NotFound)?;
        // Una unidad de red con letra se resuelve a una ruta de red.
        let key = Key::new(&root)?;
        let lent = self.lent(&key);
        let deep = !key.names.is_empty() && !self.home_within(&key);
        Ok(Folder { root, deep, lent })
    }

    /// El archivo (con `directory`, la carpeta de un listado) que un documento de `folder` pide como
    /// `path`, resuelto: quien lo abra comprueba que abrio ese. `shown` es esa carpeta como la nombra
    /// la URL del documento: lo de fuera se rechaza por el nombre, sin tocar el disco.
    pub fn local_file(&self, folder: &Folder, shown: &Path, path: &Path, kind: Kind, directory: bool) -> Result<PathBuf, WalkError> {
        let names = relative(shown, path).ok_or(WalkError::Refused)?;
        if !folder.deep && names.len() > usize::from(!directory) {
            return Err(WalkError::Refused);
        }
        if names.is_empty() && !directory {
            return Err(WalkError::TypeMismatch);
        }
        let found = self.walk(&folder.root, &names, directory, |key| !self.is_data(key) && self.allows_lent(key, folder.lent).is_ok())?;
        taken(found, kind, directory)
    }

    /// [`Places::local_file`] con «todo el disco»: cualquier archivo de este equipo que sea de los
    /// que `kind` toma, este donde este. Siguen vetadas las rutas de red, las de dispositivo, los
    /// flujos, los nombres que Windows lea de otra forma y los datos del navegador, y siguen sin
    /// seguirse enlaces ni uniones (los de encima de la carpeta del documento si, como antes).
    ///
    /// `own_machine` dice de la raiz de una unidad (`C:\`) si es un disco de este equipo, sin
    /// tocarla: una unidad de red no se mira siquiera. La del documento vale sin preguntar.
    pub fn disk_file(
        &self,
        folder: &Folder,
        shown: &Path,
        path: &Path,
        kind: Kind,
        directory: bool,
        own_machine: impl Fn(&Path) -> bool,
    ) -> Result<PathBuf, WalkError> {
        let (root, names) = match relative(shown, path) {
            Some(names) => (folder.root.clone(), names),
            None => from_drive(&folder.root, path, own_machine)?,
        };
        if names.is_empty() && !directory {
            return Err(WalkError::TypeMismatch);
        }
        let found = self.walk(&root, &names, directory, |key| !self.is_data(key))?;
        taken(found, kind, directory)
    }

    fn is_data(&self, key: &Key) -> bool {
        self.data.iter().any(|d| key.within(d))
    }
}

/// Con que se reconoce el documento del disco `path` para guardar lo suyo: la URL `file:` de su
/// ruta de verdad, la misma se nombre como se nombre (mayusculas, nombres cortos, enlaces). La de
/// un sitio nunca empieza asi y cada archivo tiene la suya. `None`: de red, de dispositivo, un
/// flujo, una carpeta o algo que no se resuelve.
pub fn storage_key(path: &Path) -> Option<String> {
    // Antes de resolverla: una ruta de red no se toca. Un flujo (`a.html:otro`) no es el archivo.
    Key::new(path).ok()?;
    if path.components().any(|c| matches!(c, Component::Normal(n) if n.to_string_lossy().contains(':'))) {
        return None;
    }
    let real = std::fs::canonicalize(path).ok()?;
    // Una unidad de red con letra se resuelve a una ruta de red.
    Key::new(&real).ok()?;
    real.is_file().then(|| key_of(&real))?
}

/// La de la ruta resuelta `real`. `None` si no es texto: dos nombres distintos no pueden dar la misma.
fn key_of(real: &Path) -> Option<String> {
    let path = real.to_str()?;
    // Donde `\` separa (Windows); en otra parte es una letra mas del nombre.
    let path = match std::path::MAIN_SEPARATOR {
        '\\' => path.strip_prefix(r"\\?\").unwrap_or(path).replace('\\', "/"),
        _ => path.to_string(),
    };
    let mut key = String::from(if path.starts_with('/') { "file://" } else { "file:///" });
    for c in path.chars() {
        // Lo que en una URL empieza otra cosa, escapado: la clave se lee como la URL que es.
        match c {
            '%' | '?' | '#' => write!(key, "%{:02X}", u32::from(c)).ok()?,
            c => key.push(c),
        }
    }
    Some(key)
}

/// La ruta resuelta de lo encontrado, si `kind` lo toma. La extension es la del nombre de verdad:
/// uno corto la recorta (`datos.jsonx` es `DATOS~1.JSO`).
fn taken((_, real): (PathBuf, PathBuf), kind: Kind, directory: bool) -> Result<PathBuf, WalkError> {
    if !directory && !real.extension().and_then(|e| e.to_str()).is_some_and(|e| kind.takes(e)) {
        return Err(WalkError::Refused);
    }
    Ok(real)
}

/// Si el archivo `path` esta en la carpeta en la que se nombra. Un enlace a otra parte no lo esta:
/// la carpeta de la que leeria su documento y lo que guardaria serian de sitios distintos.
pub fn lives_where_named(path: &Path) -> bool {
    // Antes de resolverla: una ruta de red no se toca.
    let Some(folder) = path.parent().filter(|_| Key::new(path).is_ok()) else { return false };
    matches!((std::fs::canonicalize(path), std::fs::canonicalize(folder)), (Ok(real), Ok(folder)) if real.parent() == Some(folder.as_path()))
}

/// La raiz resuelta de la unidad de `path` y los nombres que hay de ella hasta el. `own`: la carpeta
/// resuelta del documento, cuya unidad ya se sabe que no es de red.
fn from_drive(own: &Path, path: &Path, own_machine: impl Fn(&Path) -> bool) -> Result<(PathBuf, Vec<String>), WalkError> {
    // Ni de red, ni de dispositivo, ni con `..`.
    let key = Key::new(path).map_err(|_| WalkError::Refused)?;
    if !path.is_absolute() {
        return Err(WalkError::Refused);
    }
    let mut root = PathBuf::new();
    let mut names = Vec::new();
    for c in path.components() {
        match c {
            Component::Prefix(p) => match p.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) => root.push(format!("{}:\\", char::from(d))),
                _ => return Err(WalkError::Refused),
            },
            Component::RootDir => {
                if root.as_os_str().is_empty() {
                    root.push("/");
                }
            }
            Component::Normal(n) => names.push(n.to_str().ok_or(WalkError::Name)?.to_string()),
            _ => return Err(WalkError::Refused),
        }
    }
    let same = Key::new(own).is_ok_and(|o| o.drive() == key.drive());
    if !same && !own_machine(&root) {
        return Err(WalkError::Refused);
    }
    // Una unidad de red con letra se resuelve a una ruta de red.
    let root = std::fs::canonicalize(&root).map_err(|_| WalkError::NotFound)?;
    Key::new(&root).map_err(|_| WalkError::Refused)?;
    Ok((root, names))
}

#[cfg(test)]
mod tests;
