//! Lo de una compilacion de ensayo: la instalacion, el registro y las raices son los del sello, cada
//! arranque queda apuntado y se puede hacer que una version falle o que el programa muera en un paso.

use crate::{Env, Keeper};
use sillar_rehearsal::{Fail, MARK, stamp};
use sillar_update::{Trust, Version};
use std::ffi::OsString;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// `release.yml` compila con esta variable: una compilacion de ensayo no llega a hacerse ahi.
const _: () = assert!(option_env!("SILLAR_PUBLICACION").is_none(), "una compilacion de ensayo no se publica");

/// Mas cortos que los de verdad: el ensayo colgado se prueba.
const TRIAL: Duration = Duration::from_secs(30);
const PATIENCE: Duration = Duration::from_secs(30);

pub fn program_version() -> &'static str {
    &stamp().version
}

pub fn shown_version() -> String {
    sillar_strings::rehearsal_version(program_version())
}

impl Env {
    /// La copia instalada de un ensayo, tambien con un guion de pruebas, que es como se conduce.
    pub fn installed(_version: &str, _test_mode: bool) -> Option<Env> {
        let stamp = stamp();
        let (system, paths) = sillar_setup::user_system().ok()?;
        let (major, minor, patch) = sillar_sys::system::windows_version().unwrap_or_default();
        let env = Env {
            updates: stamp.updates(),
            paths,
            system,
            me: std::env::current_exe().ok()?,
            trust: Trust { roots: stamp.roots.map(Some), min_epoch: 1 },
            current: Version::parse(&stamp.version)?,
            os: Version { major, minor, patch },
            now: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            lock: sillar_setup::SETUP_LOCK.into(),
            trial: TRIAL,
            patience: PATIENCE,
            cut: Box::new(|step| {
                // Como un corte de luz: sin cerrar ni apuntar nada.
                if stamp.take_cut(&format!("{step:?}")) {
                    stamp.log(&format!("corte {step:?} {}", stamp.version));
                    std::process::exit(9);
                }
            }),
            starting: None,
            free: Box::new(|dir| sillar_sys::system::disk_space(dir).ok().map(|s| s.0)),
            skip_session: false,
            notice: None,
        };
        env.in_installation().then_some(env)
    }
}

impl Keeper {
    pub fn boot(version: &str, test_mode: bool, args: &[OsString]) -> Option<Keeper> {
        let stamp = stamp();
        stamp.log(&format!("arranque {} {} {MARK}", stamp.version, std::process::id()));
        let Some(env) = Env::installed(version, test_mode) else { return Some(Keeper::default()) };
        let keeper = Keeper::with(env, args);
        let Some(keeper) = keeper else {
            stamp.log(&format!("cede {} {}", stamp.version, std::process::id()));
            return None;
        };
        if let Some(notice) = keeper.notice() {
            stamp.log(&format!("aviso {} {notice}", stamp.version));
        }
        if keeper.skips_session() {
            stamp.log(&format!("sin-sesion {}", stamp.version));
        }
        if stamp.fail == Fail::Start {
            // Contado el arranque, y sin llegar a pintar nada.
            stamp.log(&format!("muere {} {}", stamp.version, std::process::id()));
            std::process::exit(3);
        }
        Some(keeper)
    }
}

/// Con `--ensayo`: la version hecha para fallarlo, lo falla.
pub(crate) fn before_trial() {
    let stamp = stamp();
    stamp.log(&format!("ensayo {} {}", stamp.version, std::process::id()));
    match stamp.fail {
        Fail::Trial => std::process::exit(3),
        Fail::Hang => std::thread::sleep(Duration::from_secs(600)),
        _ => {}
    }
}
