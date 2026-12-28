//! Instalador de Sillar en Windows, dentro del propio ejecutable: instalar, actualizar y desinstalar para un
//! solo usuario, sin permisos de administrador.
//!
//! La logica ([`install`], [`uninstall`]) habla con Windows solo a traves de [`System`] y [`Ui`] y con las
//! carpetas que le den ([`Paths`]): las pruebas usan una carpeta temporal y un registro en memoria.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]
#![cfg(windows)]

mod command;
mod files;
mod install;
mod plan;
mod uninstall;
// Una compilacion de ensayo no lleva nada que toque el Windows de verdad.
#[cfg_attr(feature = "ensayo", path = "rehearsal.rs")]
mod windows;

#[cfg(test)]
mod tests;

pub use command::{Action, Options, parse};
pub use install::{install, refresh, registered_version};
pub use uninstall::{PROFILE_MARKERS, uninstall};
pub use windows::{run_if_asked, user_system};

use std::io;
use std::path::{Path, PathBuf};

/// Nombre del programa instalado.
pub const EXE_NAME: &str = "sillar.exe";
/// La version nueva, preparada junto al programa (`sillar-upgrade`).
pub const NEW_NAME: &str = "sillar-nuevo.exe";
/// La version anterior, por si hay que volver.
pub const PREVIOUS_NAME: &str = "sillar-anterior.exe";
/// Lo que se recuerda del cambio de version.
pub const STATE_NAME: &str = "cambio.estado";
/// Cerrojos del cambio de version, que se borran al cerrarse: el de quien cambia archivos y el de un arranque.
pub const LOCK_NAME: &str = "cambio.cerrojo";
pub const START_NAME: &str = "cambio.arranque";
/// Lo que un cambio de version puede dejar en la carpeta del programa.
pub(crate) const UPDATE_NAMES: [&str; 5] = [NEW_NAME, PREVIOUS_NAME, STATE_NAME, LOCK_NAME, START_NAME];
/// El cerrojo (mutex con nombre) de quien cambia los archivos del programa: uno a la vez.
pub const SETUP_LOCK: &str = if cfg!(feature = "ensayo") { "sillar.setup.ensayo" } else { "sillar.setup" };

/// Codigo de salida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Done = 0,
    Failed = 1,
    Usage = 2,
    /// Sillar esta abierto, u otro instalador en marcha.
    Running = 3,
    Cancelled = 4,
    /// Hay instalada una version mas nueva y no se pidio sustituirla.
    Newer = 5,
}

/// Lo que el instalador toca de Windows. El registro es siempre el del usuario.
pub trait System {
    fn set_string(&mut self, key: &str, name: &str, value: &str) -> io::Result<()>;
    fn set_dword(&mut self, key: &str, name: &str, value: u32) -> io::Result<()>;
    fn string(&self, key: &str, name: &str) -> io::Result<Option<String>>;
    fn delete_value(&mut self, key: &str, name: &str) -> io::Result<()>;
    /// Con subclaves falla.
    fn delete_key(&mut self, key: &str) -> io::Result<()>;
    fn create_shortcut(&mut self, link: &Path, target: &Path, description: &str) -> io::Result<()>;
    fn associations_changed(&mut self);
    /// Si un Sillar abierto, que no sea este proceso, ejecuta `exe`.
    fn running(&self, exe: &Path) -> bool;
    /// Si un navegador abierto tiene el perfil de `dir`.
    fn profile_in_use(&self, dir: &Path) -> bool;
}

/// Lo que se le dice y pregunta al usuario. En modo silencioso no se llama.
pub trait Ui {
    fn confirm(&mut self, text: &str, default_yes: bool) -> bool;
    /// «Reintentar» o «Cancelar».
    fn retry(&mut self, text: &str) -> bool;
    fn info(&mut self, text: &str);
    fn error(&mut self, text: &str);
}

/// Donde se instala y lo que hay alrededor.
#[derive(Clone, Debug)]
pub struct Paths {
    /// La carpeta del programa, que es solo suya.
    pub install: PathBuf,
    pub start_menu: PathBuf,
    pub desktop: PathBuf,
    /// Temporales del usuario.
    pub temp: PathBuf,
    /// El perfil del navegador, si se sabe donde esta.
    pub profile: Option<PathBuf>,
    /// La carpeta de las descargas de versiones nuevas, si se sabe donde esta.
    pub updates: Option<PathBuf>,
}

impl Paths {
    pub fn exe(&self) -> PathBuf {
        self.install.join(EXE_NAME)
    }
}

/// El programa que se ejecuta: el que se instala, o el instalado que se desinstala.
#[derive(Clone, Debug)]
pub struct Package {
    pub exe: PathBuf,
    pub version: String,
}
