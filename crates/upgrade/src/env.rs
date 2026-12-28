//! Lo que hace falta para cambiar de version: donde esta cada cosa, con que se comprueba y el estado.

use crate::{Notice, State, files, state};
#[cfg(not(feature = "ensayo"))]
use sillar_setup::SETUP_LOCK;
use sillar_setup::{EXE_NAME, LOCK_NAME, Paths, System};
use sillar_sys::system::SingleInstance;
use sillar_update::{Trust, Version};
use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;
use std::time::Duration;
#[cfg(not(feature = "ensayo"))]
use std::time::{SystemTime, UNIX_EPOCH};

/// Lo que se espera a que acabe el ensayo.
#[cfg(not(feature = "ensayo"))]
const TRIAL: Duration = Duration::from_secs(60);
/// Lo que insiste el que activa mientras el viejo termina de soltar el programa.
#[cfg(not(feature = "ensayo"))]
const PATIENCE: Duration = Duration::from_secs(30);

/// Los puntos de un cambio de version, en su orden: las pruebas cortan en cada uno.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// `sillar-nuevo.exe` escrito.
    Copied,
    /// Pasado el ensayo.
    Tried,
    /// `sillar-anterior.exe` guardado.
    Saved,
    /// Apuntado lo que se va a hacer.
    Marked,
    /// Lanzado el que activa (o el que vuelve).
    Launched,
    /// El que activa sabe que el viejo ha salido.
    Waited,
    /// `sillar.exe` es ya el otro.
    Renamed,
    /// Apuntado.
    Recorded,
    /// Licencias y registro puestos.
    Registered,
}

/// Lo libre en el disco de una carpeta; `None` si no se sabe.
pub type Free = Box<dyn Fn(&std::path::Path) -> Option<u64>>;

/// Lo que hace falta para cambiar de version.
pub struct Env {
    pub paths: Paths,
    pub system: Box<dyn System>,
    /// La carpeta de las descargas (`Actualizaciones`).
    pub updates: PathBuf,
    /// El programa que se ejecuta.
    pub me: PathBuf,
    pub trust: Trust,
    /// La version de este programa.
    pub current: Version,
    pub os: Version,
    /// Segundos Unix.
    pub now: u64,
    /// El cerrojo compartido con el instalador.
    pub lock: String,
    /// Plazo del ensayo.
    pub trial: Duration,
    /// Lo que insiste el que activa.
    pub patience: Duration,
    /// Se llama tras cada paso: las pruebas cortan ahi.
    pub cut: Box<dyn Fn(Step)>,
    /// Lo que tiene este arranque desde [`startup`] hasta [`started_well`], para que otro a la vez no
    /// cuente como fallido: hay que conservar el `Env` hasta entonces.
    pub starting: Option<File>,
    pub free: Free,
    /// Lo pone [`startup`]: abrir sin restaurar la sesion, y ofrecerlo.
    pub skip_session: bool,
    /// Lo que hay que contar en este arranque.
    pub notice: Option<Notice>,
}

/// El cerrojo del instalador, que vale en esta sesion de Windows, y el archivo, que vale entre sesiones.
pub(crate) struct Lock {
    _setup: SingleInstance,
    _file: File,
}

impl Env {
    /// El de este equipo. `None`, y no se cambia nada, si este programa no es la copia instalada (la
    /// suelta, otra carpeta) o esta en modo de prueba. El de un ensayo esta en `rehearsal.rs`.
    #[cfg(not(feature = "ensayo"))]
    pub fn installed(version: &str, test_mode: bool) -> Option<Env> {
        if test_mode {
            return None;
        }
        let (system, paths) = sillar_setup::user_system().ok()?;
        let paths_updates = paths.updates.clone();
        let (major, minor, patch) = sillar_sys::system::windows_version().unwrap_or_default();
        let env = Env {
            paths,
            system,
            updates: paths_updates?,
            me: std::env::current_exe().ok()?,
            trust: sillar_update::TRUST,
            current: Version::parse(version)?,
            os: Version { major, minor, patch },
            now: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            lock: SETUP_LOCK.into(),
            trial: TRIAL,
            patience: PATIENCE,
            cut: Box::new(|_| {}),
            starting: None,
            free: Box::new(|dir| sillar_sys::system::disk_space(dir).ok().map(|s| s.0)),
            skip_session: false,
            notice: None,
        };
        env.in_installation().then_some(env)
    }

    /// Si este programa esta en la carpeta de la copia instalada.
    pub(crate) fn in_installation(&self) -> bool {
        let lower = |p: &std::path::Path| p.to_string_lossy().to_lowercase();
        let beside = self.me.parent().is_some_and(|p| lower(p) == lower(&self.paths.install));
        beside && files::read_small(&self.paths.install.join("install.list"), 64 << 10).starts_with(b"sillar-install 1\n")
    }

    /// Si es `sillar.exe` de la copia instalada.
    pub(crate) fn is_program(&self) -> bool {
        self.me.file_name().is_some_and(|n| n.eq_ignore_ascii_case(EXE_NAME)) && self.in_installation()
    }

    /// El cerrojo, o `None` si lo tiene un instalador u otro cambio.
    pub(crate) fn acquire(&self) -> Option<Lock> {
        let setup = SingleInstance::acquire(&self.lock).ok().flatten()?;
        let file = files::exclusive(&self.paths.install.join(LOCK_NAME)).ok()?;
        Some(Lock { _setup: setup, _file: file })
    }

    pub(crate) fn state_file(&self) -> PathBuf {
        self.paths.install.join(sillar_setup::STATE_NAME)
    }

    /// El estado; el inicial si no hay, `None` si lo que hay no se entiende. Que no se pueda leer no es
    /// que no haya: tomarlo por vacio olvidaria las versiones malas.
    pub(crate) fn load(&self) -> io::Result<Option<State>> {
        let mut data = Vec::new();
        match files::hold(&self.state_file()) {
            Ok(file) => file.take(state::MAX_STATE as u64 + 1).read_to_end(&mut data)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Some(State::default())),
            Err(e) => return Err(e),
        };
        Ok(State::decode(&data))
    }

    pub(crate) fn save(&self, state: &State) -> io::Result<()> {
        sillar_sys::system::write_atomic(&self.state_file(), state.encode().as_bytes())
    }
}
