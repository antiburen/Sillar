//! `sillar --headless`, `sillar mcp`, `--version` y `--help`.
//!
//! La aplicacion corre entera, con sus procesos aislados, pero con las ventanas sin ensenar y un
//! perfil temporal que se borra al salir. Otro hilo decide que hacer y pide cada paso al de la
//! interfaz a traves de [`Shell`], que implementa la aplicacion.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod cli;
mod driver;
mod page;
mod profile;
mod session;

pub use session::{Command, Session, Shell, TabState};

/// Pestanas abiertas a la vez; quien implementa [`Shell`] cierra las que sobren.
pub const MAX_TABS: usize = page::MAX_TABS;

use std::io::Write;
use std::path::PathBuf;

/// Con que ha de arrancar la aplicacion.
pub struct Launch {
    pub profile_dir: PathBuf,
    pub size: (u32, u32),
    pub lang: Option<sillar_strings::Lang>,
    pub session: Session,
}

/// Si los argumentos piden algo de aqui, lo hace y da el codigo de salida. `run` arranca la
/// aplicacion y vuelve cuando se cierra.
pub fn main(args: &[String], version: &str, run: impl FnOnce(Launch) -> i32) -> Option<i32> {
    let asked = cli::parse(args)?;
    sillar_sys::console::attach_parent();
    let system = sillar_sys::system::preferred_languages().unwrap_or_default();
    let spanish = system.first().is_some_and(|l| l.starts_with("es"));
    let lang = asked.as_ref().ok().and_then(cli::Asked::lang);
    sillar_strings::set_lang(lang.unwrap_or(if spanish { sillar_strings::Lang::Es } else { sillar_strings::Lang::En }));
    let say = |text: String| {
        // Quien lee puede haber cerrado la tuberia.
        let _ = writeln!(std::io::stdout(), "{text}");
        Some(0)
    };
    let refuse = |why: &str, code| {
        let _ = writeln!(std::io::stderr(), "sillar: {why}");
        Some(code)
    };
    let job = match asked {
        Err(why) => return refuse(&why, 2),
        Ok(cli::Asked::Version) => return say(format!("Sillar {version}")),
        Ok(cli::Asked::Help) => return say(sillar_strings::cli_help().trim_end().to_string()),
        Ok(cli::Asked::Run(job)) => job,
    };
    let profile = match profile::Temporary::create() {
        Ok(p) => p,
        Err(e) => return refuse(&format!("cannot create a temporary profile: {e}"), 1),
    };
    // La salida del protocolo, apartada antes de que nada mas pueda escribir en ella.
    let out = match job.mode {
        cli::Mode::Mcp => match sillar_sys::console::take_stdout() {
            Ok(out) => Some(out),
            Err(e) => return refuse(&format!("no standard output: {e}"), 2),
        },
        cli::Mode::Once(_) => None,
    };
    sillar_sys::window::set_headless(true);
    let (size, lang) = (job.size, job.lang);
    let (session, outcome) = Session::new(driver::work(job, out, version.to_string()));
    let ran = run(Launch { profile_dir: profile.path().to_path_buf(), size, lang, session });
    let code = outcome.code().unwrap_or(if ran == 0 { 1 } else { ran });
    drop(profile);
    Some(code)
}
