//! `--activar`: el programa que va a ser `sillar.exe` (la nueva, o la anterior que vuelve) se renombra a
//! si mismo sobre el cuando el que lo lanzo ha salido, y lo lanza.

use crate::state::{Notice, Phase};
use crate::{Env, Step, files};
use sillar_setup::{NEW_NAME, PREVIOUS_NAME};
use sillar_sys::install::{open_to_rename, program_command, rename_open};
use std::ffi::OsString;
use std::io::{self, Read};
use std::time::{Duration, Instant};

/// Todo lo del arranque con [`crate::ACTIVATE_FLAG`]; `args`, lo que viene detras. Devuelve el codigo
/// de salida: 0 si `sillar.exe` ha cambiado. Acabe como acabe, lanza el `sillar.exe` que haya.
pub fn activate(env: &mut Env, args: &[OsString]) -> i32 {
    let named = |name: &str| env.me.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name));
    let returning = named(PREVIOUS_NAME);
    if !(returning || named(NEW_NAME)) || !env.in_installation() {
        return 1;
    }
    // Se cierra cuando ha salido el que lo lanzo.
    let _ = io::copy(&mut io::stdin().lock().take(1 << 16), &mut io::sink());
    (env.cut)(Step::Waited);
    let changed = take_place(env, returning);
    let started = program_command(&env.paths.exe()).args(args).spawn();
    i32::from(!(changed && started.is_ok()))
}

/// Insiste en `what` mientras dure la paciencia.
fn insist<T>(patience: Duration, mut what: impl FnMut() -> Option<T>) -> Option<T> {
    let started = Instant::now();
    loop {
        if let Some(done) = what() {
            return Some(done);
        }
        if started.elapsed() >= patience {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn take_place(env: &mut Env, returning: bool) -> bool {
    let Some(_lock) = insist(env.patience, || env.acquire()) else { return false };
    let Ok(Some(mut state)) = env.load() else { return false };
    let build = match (state.phase, returning) {
        (Phase::Activating, false) => state.new,
        (Phase::Returning, true) => state.previous,
        _ => None,
    };
    let (Some(build), Some(new)) = (build, state.new) else { return false };
    let exe = env.paths.exe();
    // Con el archivo cogido desde que se resume hasta que se renombra: se pone lo comprobado.
    let file = files::real_folder(&env.paths.install).ok().and_then(|()| insist(env.patience, || open_to_rename(&env.me).ok()));
    let file = file.filter(|f| files::check_plain(f, &env.me).is_ok() && files::digest(f).is_ok_and(|d| d == build.sha256));
    let renamed = file.is_some_and(|f| {
        // El que acaba de salir y sus hijos pueden tardar en soltarlo; otra ventana no lo suelta.
        insist(env.patience, || if env.system.running(&exe) { None } else { rename_open(&f, &exe).ok() }).is_some()
    });
    if !renamed {
        state.postpone(new.version, env.now);
        if !returning {
            state.abandon();
        }
        let _ = env.save(&state);
        return false;
    }
    (env.cut)(Step::Renamed);
    if returning {
        state.settle();
        state.notice = Some(Notice::Returned(new.version));
    } else {
        state.on_trial(env.now);
    }
    // Si algo de esto falla, lo arregla el arranque siguiente.
    let _ = env.save(&state);
    (env.cut)(Step::Recorded);
    let _ = sillar_setup::refresh(env.system.as_mut(), &env.paths, &build.version.to_string());
    (env.cut)(Step::Registered);
    true
}
