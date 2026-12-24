//! Los sitios que no se dan a una pagina.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf, Prefix};

/// Por que no se da lo elegido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Una unidad o carpeta de red.
    Network,
    /// Una ruta de dispositivo.
    Device,
    /// Una carpeta del sistema, de los programas o de sus datos, o las del navegador.
    System,
    /// Claves, contrasenas o configuracion que ejecuta codigo en la carpeta del usuario.
    Credentials,
    /// La raiz de una unidad.
    DriveRoot,
    /// La carpeta del usuario, el escritorio, los documentos o las descargas enteras para escribir.
    WholeFolder,
    /// Ya no esta o no es del tipo pedido.
    NotFound,
}

/// Una ruta resuelta, partida para compararla sin distinguir mayusculas: la unidad y los nombres.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    drive: String,
    pub(crate) names: Vec<String>,
}

impl Key {
    /// `Err`: de red o de dispositivo.
    pub(crate) fn new(path: &Path) -> Result<Key, Refusal> {
        let mut drive = String::new();
        let mut names = Vec::new();
        for c in path.components() {
            match c {
                Component::Prefix(p) => match p.kind() {
                    Prefix::Disk(d) | Prefix::VerbatimDisk(d) => drive = char::from(d.to_ascii_lowercase()).to_string(),
                    Prefix::UNC(..) | Prefix::VerbatimUNC(..) => return Err(Refusal::Network),
                    Prefix::Verbatim(_) | Prefix::DeviceNS(_) => return Err(Refusal::Device),
                },
                Component::Normal(n) => names.push(n.to_string_lossy().to_lowercase()),
                Component::RootDir | Component::CurDir => {}
                Component::ParentDir => return Err(Refusal::Device),
            }
        }
        Ok(Key { drive, names })
    }

    /// `self` es `tree` o esta dentro.
    pub(crate) fn within(&self, tree: &Key) -> bool {
        self.drive == tree.drive && self.names.len() >= tree.names.len() && self.names[..tree.names.len()] == tree.names[..]
    }
}

/// Los sitios vetados.
#[derive(Debug, Default)]
pub struct Places {
    /// No se dan, ni nada de dentro.
    trees: Vec<Key>,
    /// La carpeta del usuario.
    home: Option<Key>,
    /// No se dan enteras para escribir.
    whole: Vec<Key>,
}

/// Nombres directamente bajo la carpeta del usuario que no se dan, ademas de los que empiezan por
/// punto.
const HOME_REFUSED: [&str; 3] = ["bin", "vimfiles", "_vimrc"];
/// Carpetas de arranque de las consolas, bajo los documentos.
const SHELL_PROFILES: [&str; 2] = ["windowspowershell", "powershell"];
const DOCUMENTS: [&str; 3] = ["documents", "my documents", "documentos"];

/// La ruta resuelta si existe; si no, la dada.
fn resolved(path: PathBuf) -> PathBuf {
    std::fs::canonicalize(&path).unwrap_or(path)
}

impl Places {
    /// Con las variables de entorno de `var` y lo propio del navegador (su ejecutable y su
    /// carpeta, y la del perfil).
    pub fn from_env(var: impl Fn(&str) -> Option<OsString>, own: &[PathBuf]) -> Places {
        let path = |name: &str| var(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = path("USERPROFILE").or_else(|| path("HOME"));
        let system = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData", "APPDATA", "LOCALAPPDATA"];
        let mut trees: Vec<PathBuf> = system.iter().filter_map(|n| path(n)).collect();
        let mut whole = Vec::new();
        if let Some(h) = &home {
            trees.push(h.join("AppData"));
            whole.push(h.clone());
            for name in ["Desktop", "Documents", "Downloads"] {
                whole.push(h.join(name));
            }
            // Movidas a la carpeta sincronizada.
            if let Some(synced) = path("OneDrive") {
                for name in ["Desktop", "Documents"] {
                    whole.push(synced.join(name));
                }
                whole.push(synced);
            }
        }
        let key = |p: PathBuf| Key::new(&resolved(p)).ok().filter(|k| !k.names.is_empty());
        let home = home.and_then(key);
        let whole: Vec<Key> = whole.into_iter().filter_map(key).collect();
        let mut trees: Vec<Key> = trees.into_iter().filter_map(key).collect();
        // Un ejecutable suelto en las descargas no las veta enteras: se veta el, no su carpeta.
        let broad = |k: &Key| whole.contains(k) || home.as_ref().is_some_and(|h| h.within(k));
        trees.extend(own.iter().cloned().filter_map(key).filter(|k| !broad(k)));
        Places { trees, home, whole }
    }

    /// Si la ruta resuelta `key` se puede tocar.
    pub(crate) fn allows(&self, key: &Key) -> Result<(), Refusal> {
        if self.trees.iter().any(|t| key.within(t)) {
            return Err(Refusal::System);
        }
        let Some(home) = self.home.as_ref().filter(|h| key.within(h)) else { return Ok(()) };
        let below = &key.names[home.names.len()..];
        if below.first().is_some_and(|n| n.starts_with('.') || HOME_REFUSED.contains(&n.as_str())) {
            return Err(Refusal::Credentials);
        }
        if below.windows(2).any(|w| DOCUMENTS.contains(&w[0].as_str()) && SHELL_PROFILES.contains(&w[1].as_str())) {
            return Err(Refusal::Credentials);
        }
        Ok(())
    }

    /// Lo que el usuario eligio en el selector: su ruta resuelta si se puede dar, para leer o
    /// tambien para escribir (`write`).
    pub fn pick(&self, chosen: &Path, directory: bool, write: bool) -> Result<PathBuf, Refusal> {
        // Antes de resolverla: una ruta de red no se toca.
        Key::new(chosen)?;
        let path = std::fs::canonicalize(chosen).map_err(|_| Refusal::NotFound)?;
        let key = Key::new(&path)?;
        self.allows(&key)?;
        let meta = std::fs::metadata(&path).map_err(|_| Refusal::NotFound)?;
        if meta.is_dir() != directory || (!directory && !meta.is_file()) {
            return Err(Refusal::NotFound);
        }
        if directory {
            if key.names.is_empty() {
                return Err(Refusal::DriveRoot);
            }
            if write && (self.whole.contains(&key) || self.home.as_ref().is_some_and(|h| h.within(&key))) {
                return Err(Refusal::WholeFolder);
            }
        }
        Ok(path)
    }
}
