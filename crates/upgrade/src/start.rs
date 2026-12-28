//! Lo que hace `sillar.exe` al arrancar: contar el intento, terminar un cambio a medias y, si la puesta
//! no llega a estar bien, volver a la anterior.

use crate::state::{Notice, Phase, State};
use crate::{Env, Handover, Step, files};
use sillar_setup::{NEW_NAME, PREVIOUS_NAME, START_NAME};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;

/// Arranques seguidos sin llegar a estar bien tras los que se vuelve.
const ATTEMPTS: u32 = 3;
/// Cuando se borra la anterior: pasado este tiempo y con estos arranques buenos.
const KEEP: u64 = 7 * 86_400;
pub(crate) const GOOD: u32 = 3;
/// Una vuelta que no se consigue en este tiempo se deja, para que pueda entrar una version mas nueva.
const GIVE_UP: u64 = 3 * 86_400;
/// Pasado esto, un arranque que sigue sin estar bien esta colgado y el siguiente vuelve a contar.
const SLOW: u64 = 120;

pub enum Startup {
    /// Seguir arrancando.
    Run,
    /// Vuelve la anterior: salir ya, sin soltar esto antes.
    Leave(Handover),
}

/// Lo primero que hace el proceso principal del navegador, antes de nada que pueda fallar o colgarse.
/// Con otra copia abierta, o un instalador en marcha, no toca nada.
pub fn startup(env: &mut Env, args: &[OsString]) -> Startup {
    if !env.is_program() || env.system.running(&env.paths.exe()) {
        return Startup::Run;
    }
    let Some(lock) = env.acquire() else { return Startup::Run };
    let Ok(Some(mut state)) = env.load() else { return Startup::Run };
    let before = state.clone();
    let current = env.current;
    let (new, previous) = (state.new.map(|b| b.version), state.previous);
    // Un corte entre el renombrado de la vuelta y su apunte: el aviso se debe igual.
    if state.phase == Phase::Returning && previous.is_some_and(|p| p.version == current) {
        state.notice = new.map(Notice::Returned).or(state.notice);
    }
    if state.phase == Phase::Activating {
        if new == Some(current) {
            // Se corto entre el renombrado y el apunte.
            state.on_trial(env.now);
        } else {
            // El que activaba no llego a apuntar como acabo.
            if let Some(version) = new {
                state.interrupted(version, env.now);
            }
            state.abandon();
        }
    }
    // La anterior, si sigue siendo la que se guardo; `Err` si ahora no se puede mirar.
    let way_back = || -> io::Result<Option<File>> {
        let file = match files::hold(&env.paths.install.join(PREVIOUS_NAME)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        let digest = files::digest(&file)?;
        Ok(previous.filter(|p| p.sha256 == digest).map(|_| file))
    };
    let mut leaving = None;
    match (state.phase, new) {
        (Phase::Trial, Some(new)) if new == current => {
            // El icono pulsado otra vez mientras el primero aun arranca no es un intento fallido.
            env.starting = files::exclusive(&env.paths.install.join(START_NAME)).ok();
            if env.starting.is_some() || env.now.abs_diff(state.counted) >= SLOW {
                state.counted = env.now;
                // Ya van dos sin llegar: que lo que la sesion restaura no la haga parecer rota.
                env.skip_session = state.tries >= ATTEMPTS - 1;
                let spent = state.tries >= ATTEMPTS && !state.postponed(new, env.now);
                if let Some(Ok(Some(file))) = spent.then(way_back) {
                    state.condemn(new);
                    state.phase = Phase::Returning;
                    state.since = env.now;
                    state.tries = 1;
                    leaving = Some(file);
                } else {
                    state.tries = state.tries.saturating_add(1);
                }
            }
        }
        (Phase::Returning, Some(new)) if previous.is_some_and(|p| p.version != current) => {
            if env.now.saturating_sub(state.since) >= GIVE_UP {
                state.abandon();
            } else if !state.postponed(new, env.now) {
                match way_back() {
                    // Tambien el que vuelve puede no llegar: que no impida abrir.
                    Ok(Some(_)) if state.tries >= ATTEMPTS => {
                        state.postpone(new, env.now);
                        state.tries = 0;
                    }
                    Ok(Some(file)) => {
                        state.tries += 1;
                        leaving = Some(file);
                    }
                    Ok(None) => state.settle(),
                    // Ocupada: en otro arranque.
                    Err(_) => {}
                }
            }
        }
        // Volvio, o alguien instalo otra a mano.
        (Phase::Trial | Phase::Returning, _) => state.settle(),
        _ => {}
    }
    env.notice = state.notice;
    if state != before && env.save(&state).is_err() {
        return Startup::Run;
    }
    if let Some(file) = leaving {
        (env.cut)(Step::Marked);
        match Handover::launch(&env.paths.install.join(PREVIOUS_NAME), args, file, lock) {
            Ok(handover) => {
                (env.cut)(Step::Launched);
                return Startup::Leave(handover);
            }
            Err(_) => {
                if let Some(version) = new {
                    state.postpone(version, env.now);
                    let _ = env.save(&state);
                }
            }
        }
        return Startup::Run;
    }
    tidy(env, &state);
    if matches!(state.phase, Phase::Idle | Phase::Trial) {
        sync_registry(env);
    }
    Startup::Run
}

/// Quita lo que ya no hace falta.
fn tidy(env: &Env, state: &State) {
    // Si la puesta esta condenada, la anterior es la unica que se sabe que arranca.
    if state.phase == Phase::Idle && !state.bad.contains(&env.current) {
        let _ = fs::remove_file(env.paths.install.join(PREVIOUS_NAME));
    }
    if state.phase != Phase::Returning {
        let _ = fs::remove_file(env.paths.install.join(NEW_NAME));
    }
    for name in [NEW_NAME, PREVIOUS_NAME] {
        let _ = fs::remove_file(files::staged(&env.paths.install.join(name)));
    }
}

/// Que las licencias y el registro digan la version puesta, si un corte lo dejo a medias.
fn sync_registry(env: &mut Env) {
    let current = env.current.to_string();
    if sillar_setup::registered_version(env.system.as_ref()).ok().flatten().is_some_and(|v| v != current) {
        let _ = sillar_setup::refresh(env.system.as_mut(), &env.paths, &current);
    }
}

/// La primera ventana se ha pintado y aguantado un minuto (o el usuario la cerro el mismo): la puesta
/// arranca bien.
pub fn started_well(env: &mut Env) {
    env.starting = None;
    if !env.is_program() {
        return;
    }
    let Some(_lock) = env.acquire() else { return };
    let Ok(Some(mut state)) = env.load() else { return };
    let before = state.clone();
    // Ha estado a la vista: contado.
    if env.notice.is_some() && state.notice == env.notice {
        state.notice = None;
    }
    // Sin intento pendiente ya esta contado.
    if state.phase == Phase::Trial && state.new.map(|b| b.version) == Some(env.current) && state.tries > 0 {
        state.tries = 0;
        state.good = state.good.saturating_add(1);
        if state.good >= GOOD && env.now.saturating_sub(state.since) >= KEEP {
            state.settle();
        }
    }
    if state != before && env.save(&state).is_ok() {
        tidy(env, &state);
    }
}
