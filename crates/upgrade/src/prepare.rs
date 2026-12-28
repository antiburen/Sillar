//! Lo que hace el programa viejo: comprobar, copiar, ensayar, guardar la anterior y lanzar al que activa.

use crate::state::{Build, Phase, State};
use crate::{ACTIVATE_FLAG, Env, Lock, Step, TRIAL_FLAG, files};
use sillar_setup::{NEW_NAME, PREVIOUS_NAME};
use sillar_sys::install::program_command;
use sillar_update::{MAX_SIGNED, MAX_STATE, Stored, Version, Wanted};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::time::{Duration, Instant};

/// Mas grande no es un programa nuestro.
const MAX_PROGRAM: u64 = 1 << 30;

/// Como acabo mal un ensayo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trial {
    Died,
    /// No acabo en el plazo.
    Hung,
    /// El sistema no dejo arrancarla.
    Blocked,
}

/// Por que no se cambia de version. No se ha cambiado nada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Este programa no instala: no lleva claves raiz.
    Off,
    /// No es `sillar.exe` de la copia instalada.
    NotInstalled,
    /// Otra ventana u otro perfil de este programa, un instalador u otro cambio en marcha.
    Busy,
    /// La puesta aun no se ha dado por buena, o esa fallo hace poco.
    NotYet,
    /// Nada que poner: sin descarga, apagado, o el manifiesto ya no vale o no es de una mas nueva.
    Nothing,
    /// Esa version ya salio mala.
    Bad,
    /// Lo descargado no es lo firmado.
    Altered,
    Trial(Trial),
    Disk(io::ErrorKind),
}

impl From<io::Error> for Refused {
    fn from(e: io::Error) -> Refused {
        Refused::Disk(e.kind())
    }
}

/// La nueva, comprobada y ensayada, en `sillar-nuevo.exe`: nadie puede tocarla mientras exista esto.
pub struct Prepared {
    _lock: Lock,
    held: File,
    state: State,
    build: Build,
}

/// El que activa esta lanzado y espera. Hay que **salir ya** y no soltar esto antes: al acabar este
/// proceso se cierran la tuberia, el archivo y el cerrojo.
pub struct Handover {
    _pipe: Option<ChildStdin>,
    _child: Child,
    _held: File,
    _lock: Lock,
}

impl Handover {
    pub(crate) fn launch(program: &Path, args: &[OsString], held: File, lock: Lock) -> io::Result<Handover> {
        let mut child = program_command(program).arg(ACTIVATE_FLAG).args(args).stdin(Stdio::piped()).spawn()?;
        Ok(Handover { _pipe: child.stdin.take(), _child: child, _held: held, _lock: lock })
    }
}

/// La descarga que se puede poner, verificada otra vez entera contra lo guardado.
fn wanted(env: &Env) -> Option<Wanted> {
    files::real_folder(&env.updates).ok()?;
    let saved = files::read_small(&env.updates.join("estado"), MAX_STATE);
    let Stored::State(known) = sillar_update::State::decode(&saved) else { return None };
    if !known.enabled {
        return None;
    }
    let signed = files::read_small(&env.updates.join("manifiesto"), MAX_SIGNED);
    sillar_update::wanted(&signed, &env.trust, &known, env.current, env.os, env.now)
}

fn package(env: &Env, version: Version) -> std::path::PathBuf {
    env.updates.join(format!("sillar-{version}.paquete"))
}

/// La version que se podria poner ahora, sin tocar nada ni resumir el paquete.
pub fn ready(env: &Env) -> Option<Version> {
    let version = wanted(env)?.version;
    let state = env.load().ok()?.unwrap_or_default();
    let usable = env.is_program() && settled(&state) && state.may_try(version, env.now);
    (usable && package(env, version).is_file()).then_some(version)
}

/// Sobre una puesta que no ha arrancado bien no se pone otra: la anterior dejaria de servir.
fn settled(state: &State) -> bool {
    state.phase == Phase::Idle || (state.phase == Phase::Trial && state.good > 0)
}

/// Deja la nueva comprobada y ensayada. Solo desde `sillar.exe` instalado, sin otra copia abierta.
pub fn prepare(env: &mut Env) -> Result<Prepared, Refused> {
    if env.trust.roots.iter().all(Option::is_none) {
        return Err(Refused::Off);
    }
    if !env.is_program() {
        return Err(Refused::NotInstalled);
    }
    let lock = env.acquire().ok_or(Refused::Busy)?;
    if env.system.running(&env.paths.exe()) {
        return Err(Refused::Busy);
    }
    // Uno que no se entiende se pisa; uno que no se puede leer, no.
    let mut state = env.load()?.unwrap_or_default();
    if !settled(&state) {
        return Err(Refused::NotYet);
    }
    let wanted = wanted(env).ok_or(Refused::Nothing)?;
    if state.bad.contains(&wanted.version) {
        return Err(Refused::Bad);
    }
    if !state.may_try(wanted.version, env.now) {
        return Err(Refused::NotYet);
    }
    files::real_folder(&env.paths.install)?;
    let new = env.paths.install.join(NEW_NAME);
    let size = wanted.artifact.size;
    files::copy(&package(env, wanted.version), &new, size)?;
    (env.cut)(Step::Copied);
    let held = files::hold(&new)?;
    if held.metadata()?.len() != size || files::digest(&held)? != wanted.artifact.sha256 {
        drop(held);
        let _ = fs::remove_file(&new);
        return Err(Refused::Altered);
    }
    if let Err(failed) = trial(&new, env.trial) {
        drop(held);
        let _ = fs::remove_file(&new);
        state.failed_trial(wanted.version, env.now);
        env.save(&state)?;
        return Err(Refused::Trial(failed));
    }
    (env.cut)(Step::Tried);
    let build = Build { version: wanted.version, sha256: wanted.artifact.sha256 };
    Ok(Prepared { _lock: lock, held, state, build })
}

fn trial(program: &Path, deadline: Duration) -> Result<(), Trial> {
    let mut command = program_command(program);
    let mut child = command.arg(TRIAL_FLAG).stdin(Stdio::null()).stdout(Stdio::null()).spawn().map_err(|_| Trial::Blocked)?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err(Trial::Died),
            Ok(None) if started.elapsed() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Trial::Hung);
            }
        }
    }
}

impl Prepared {
    pub fn version(&self) -> Version {
        self.build.version
    }

    /// Guarda la anterior y lanza la nueva para que ocupe su sitio; `args` son los argumentos con los que
    /// abrira. Se llama tras el cierre normal, y despues solo queda salir.
    pub fn hand_over(self, env: &mut Env, args: &[OsString]) -> Result<Handover, Refused> {
        let Prepared { _lock: lock, held, mut state, build } = self;
        let exe = env.paths.exe();
        let new = env.paths.install.join(NEW_NAME);
        // Abierta otra copia mientras tanto: no se entrega.
        if env.system.running(&exe) {
            drop(held);
            let _ = fs::remove_file(new);
            return Err(Refused::Busy);
        }
        let previous = env.paths.install.join(PREVIOUS_NAME);
        // Una copia y no un enlace fisico: con otro enlace, Windows si deja renombrar encima de un
        // programa en marcha.
        files::copy(&exe, &previous, MAX_PROGRAM)?;
        let sha256 = files::digest(&files::hold(&previous)?)?;
        (env.cut)(Step::Saved);
        state.phase = Phase::Activating;
        state.new = Some(build);
        state.previous = Some(Build { version: env.current, sha256 });
        (state.since, state.tries, state.good) = (0, 0, 0);
        env.save(&state)?;
        (env.cut)(Step::Marked);
        match Handover::launch(&new, args, held, lock) {
            Ok(handover) => {
                (env.cut)(Step::Launched);
                Ok(handover)
            }
            Err(_) => {
                state.failed_trial(build.version, env.now);
                state.settle();
                env.save(&state)?;
                let _ = fs::remove_file(new);
                let _ = fs::remove_file(previous);
                Err(Refused::Trial(Trial::Blocked))
            }
        }
    }
}
