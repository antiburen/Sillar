//! Los sitios que no se dan a una pagina.

use crate::names::writable_name;
use crate::vcs;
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
    /// La carpeta del usuario, el escritorio, los documentos o las descargas enteras.
    WholeFolder,
    /// Configuracion de un repositorio de codigo, que no se escribe.
    Repository,
    /// Un nombre o un tipo de archivo que no se escribe.
    FileType,
    /// Ya no esta o no es del tipo pedido.
    NotFound,
}

/// Una ruta resuelta, partida para compararla sin distinguir mayusculas: la unidad y los nombres.
/// Sirve para vetar; donde los nombres las distinguen, veta de mas y no de menos, y para saber si
/// algo esta dentro de lo elegido se comparan las rutas tal cual ([`inside`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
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

    /// La letra de su unidad, en minuscula (vacia donde no las hay).
    pub(crate) fn drive(&self) -> &str {
        &self.drive
    }

    /// `self` es `tree` o esta dentro.
    pub(crate) fn within(&self, tree: &Key) -> bool {
        self.drive == tree.drive && self.names.len() >= tree.names.len() && self.names[..tree.names.len()] == tree.names[..]
    }
}

/// Si `path` es `root` o esta dentro, dos rutas resueltas.
pub(crate) fn inside(path: &Path, root: &Path) -> bool {
    if posix() {
        return path.starts_with(root);
    }
    matches!((Key::new(path), Key::new(root)), (Ok(p), Ok(r)) if p.within(&r))
}

/// Los sitios vetados.
#[derive(Debug, Default)]
pub struct Places {
    /// No se dan, ni nada de dentro.
    trees: Vec<Key>,
    /// Lo del sistema donde no es Windows: tampoco, salvo lo de `mine` que este dentro.
    system: Vec<Key>,
    /// La carpeta del usuario y sus discos, aunque el sistema los ponga bajo lo suyo (`/root`,
    /// `/var/home`, `/run/media`).
    mine: Vec<Key>,
    /// La carpeta del usuario.
    home: Option<Key>,
    /// La temporal del usuario.
    temp: Option<Key>,
    /// No se dan enteras.
    whole: Vec<Key>,
    /// Los datos del navegador: un documento del disco no los lee nunca (ver [`Places::with_data`]).
    pub(crate) data: Vec<Key>,
}

/// Nombres directamente bajo la carpeta del usuario que no se dan, ademas de los que empiezan por
/// punto.
const HOME_REFUSED: [&str; 5] = ["bin", "vimfiles", "_vimrc", "_gvimrc", "_exrc"];
/// Carpetas de arranque de las consolas, bajo los documentos.
const SHELL_PROFILES: [&str; 2] = ["windowspowershell", "powershell"];
const DOCUMENTS: [&str; 3] = ["documents", "my documents", "documentos"];

/// Lo del sistema donde `/` es una ruta entera: como Chrome, `/dev`, `/proc` y `/sys`; ademas, lo que
/// en Windows son la carpeta del sistema, las de los programas y sus datos.
const SYSTEM_TREES: [&str; 22] = [
    "/bin",
    "/boot",
    "/dev",
    "/efi",
    "/etc",
    "/lib",
    "/lib32",
    "/lib64",
    "/libx32",
    "/opt",
    "/proc",
    "/root",
    "/run",
    "/sbin",
    "/snap",
    "/sys",
    "/usr",
    "/var/cache",
    "/var/lib",
    "/var/log",
    "/var/run",
    "/var/spool",
];
/// Dentro de lo anterior, lo que si es del usuario: los discos que monta el escritorio.
const REMOVABLE: &str = "/run/media";
/// Carpetas de XDG (y la de GnuPG) que el entorno puede poner fuera de las que empiezan por punto.
const XDG: [&str; 6] = ["XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR", "XDG_STATE_HOME", "GNUPGHOME"];

/// Si `/` es una ruta entera: no es Windows, y los nombres distinguen mayusculas.
pub(crate) fn posix() -> bool {
    Path::new("/").is_absolute()
}

/// La ruta resuelta si existe; si no, la dada.
fn resolved(path: PathBuf) -> PathBuf {
    std::fs::canonicalize(&path).unwrap_or(path)
}

impl Places {
    /// Con las variables de entorno de `var`, lo propio del navegador (su ejecutable y su
    /// carpeta, y la del perfil) y las carpetas del usuario donde el sistema diga que estan
    /// (`folders`): escritorio, documentos y descargas, que pueden haberse movido.
    pub fn from_env(var: impl Fn(&str) -> Option<OsString>, own: &[PathBuf], folders: &[PathBuf]) -> Places {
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
        for folder in folders {
            let folder = resolved(folder.clone());
            trees.extend(SHELL_PROFILES.iter().map(|n| folder.join(n)));
            whole.push(folder);
        }
        let key = |p: PathBuf| Key::new(&resolved(p)).ok().filter(|k| !k.names.is_empty());
        // Fuera de Windows, una relativa no dice cual es.
        let home = home.filter(|h| !posix() || h.is_absolute()).and_then(key);
        let whole: Vec<Key> = whole.into_iter().filter_map(key).collect();
        let mut trees: Vec<Key> = trees.into_iter().filter_map(key).collect();
        // Un ejecutable suelto en las descargas no las veta enteras: se veta el, no su carpeta.
        let broad = |k: &Key| whole.contains(k) || home.as_ref().is_some_and(|h| h.within(k));
        trees.extend(own.iter().cloned().filter_map(key).filter(|k| !broad(k)));
        let (mut system, mut mine) = (Vec::new(), Vec::new());
        if posix() {
            trees.extend(XDG.iter().filter_map(|n| path(n)).filter(|p| p.is_absolute()).filter_map(key).filter(|k| !broad(k)));
            system = SYSTEM_TREES.iter().filter_map(|p| key(PathBuf::from(p))).collect();
            match &home {
                Some(h) => {
                    // La de una cuenta del sistema puede ser una de ellas (`/bin`, `/dev`): esa no se libra.
                    let own = !system.contains(h) || Some(h) == key(PathBuf::from("/root")).as_ref();
                    mine = [own.then(|| h.clone()), key(PathBuf::from(REMOVABLE))].into_iter().flatten().collect();
                }
                // Sin saber cual es la del usuario no se sabe que guardar en ella: no se da nada.
                None => system.push(Key::default()),
            }
        }
        // Una que contuviera la del usuario quitaria vetos a lo suyo.
        let temp = path("TEMP").and_then(key).filter(|t| !home.as_ref().is_some_and(|h| h.within(t)));
        Places { trees, system, mine, home, temp, whole, data: Vec::new() }
    }

    /// Con las carpetas de datos del navegador, que ningun documento del disco lee, se lea lo que se
    /// lea. Aqui no se descarta ninguna por grande: ante la duda, se niega.
    pub fn with_data(mut self, data: &[PathBuf]) -> Places {
        self.data = data.iter().filter_map(|p| Key::new(&resolved(p.clone())).ok()).collect();
        self
    }

    /// Si la ruta resuelta `key` se puede tocar.
    pub(crate) fn allows(&self, key: &Key) -> Result<(), Refusal> {
        self.allows_lent(key, false)
    }

    /// Si `key` esta dentro de la carpeta temporal del usuario (no es ella).
    pub(crate) fn lent(&self, key: &Key) -> bool {
        self.temp.as_ref().is_some_and(|t| key.within(t) && key.names.len() > t.names.len())
    }

    /// Si la carpeta del usuario es `key` o esta dentro de ella.
    pub(crate) fn home_within(&self, key: &Key) -> bool {
        self.home.as_ref().is_some_and(|h| h.within(key))
    }

    /// [`Places::allows`]; con `lent`, sin los vetos que contienen la carpeta temporal entera.
    pub(crate) fn allows_lent(&self, key: &Key, lent: bool) -> Result<(), Refusal> {
        let spared = |tree: &Key| self.mine.iter().any(|m| m.within(tree) && key.within(m));
        let around = |tree: &Key| lent && self.temp.as_ref().is_some_and(|t| t.within(tree));
        if self.trees.iter().any(|t| key.within(t) && !around(t)) || self.system.iter().any(|t| key.within(t) && !spared(t)) {
            return Err(Refusal::System);
        }
        let Some(home) = self.home.as_ref().filter(|h| key.within(h)) else { return Ok(()) };
        let below = &key.names[home.names.len()..];
        // `snap` guarda los datos de sus programas, tambien los perfiles de los navegadores.
        if below.first().is_some_and(|n| n.starts_with('.') || HOME_REFUSED.contains(&n.as_str()) || (n == "snap" && posix())) {
            return Err(Refusal::Credentials);
        }
        if below.windows(2).any(|w| DOCUMENTS.contains(&w[0].as_str()) && SHELL_PROFILES.contains(&w[1].as_str())) {
            return Err(Refusal::Credentials);
        }
        Ok(())
    }

    /// Si se puede escribir en la ruta resuelta `path`, de carpeta o de archivo segun
    /// `directory`.
    pub fn writable(&self, path: &Path, directory: bool) -> Result<(), Refusal> {
        let key = Key::new(path)?;
        self.allows(&key)?;
        if vcs::protected(&key.names, directory) {
            return Err(Refusal::Repository);
        }
        let name = path.file_name().and_then(|n| n.to_str());
        if !directory && !name.is_some_and(writable_name) {
            return Err(Refusal::FileType);
        }
        Ok(())
    }

    /// Donde guardar lo que el usuario eligio en el selector de guardar: la ruta resuelta de un
    /// archivo que se puede crear o sustituir.
    pub fn pick_save(&self, chosen: &Path) -> Result<PathBuf, Refusal> {
        // Antes de resolverla: una ruta de red no se toca.
        Key::new(chosen)?;
        let name = chosen.file_name().and_then(|n| n.to_str()).filter(|n| writable_name(n)).ok_or(Refusal::FileType)?;
        let parent = chosen.parent().ok_or(Refusal::NotFound)?;
        let path = std::fs::canonicalize(parent).map_err(|_| Refusal::NotFound)?.join(name);
        // Ni carpetas ni enlaces.
        if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
            return Err(Refusal::NotFound);
        }
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        self.writable(&path, false)?;
        Ok(path)
    }

    /// Lo que el usuario eligio en el selector de abrir: su ruta resuelta si se puede dar.
    pub fn pick(&self, chosen: &Path, directory: bool) -> Result<PathBuf, Refusal> {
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
            // Como en Chrome, tampoco para leer.
            if self.whole.contains(&key) || self.home.as_ref().is_some_and(|h| h.within(&key)) {
                return Err(Refusal::WholeFolder);
            }
        }
        Ok(path)
    }
}
