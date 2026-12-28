//! Poner en la copia instalada la version ya descargada, y volver a la anterior si no arranca.
//!
//! El programa viejo comprueba lo firmado, lo copia a `sillar-nuevo.exe`, lo vuelve a resumir desde un
//! manejador que no suelta hasta salir, lo ensaya (`--ensayo`), guarda `sillar-anterior.exe` y lanza
//! `sillar-nuevo.exe --activar`. Este espera a que salga el viejo, se renombra a si mismo sobre
//! `sillar.exe` en un solo paso y lo lanza. La nueva cuenta sus arranques: tras tres seguidos sin llegar
//! a estar bien vuelve la anterior por el mismo camino, y su version no se reintenta.
//!
//! En ningun instante falta `sillar.exe`. **Contrato entre versiones**: `--ensayo`, `--activar` (primer
//! argumento; la entrada estandar se cierra cuando el que lo lanzo ha salido) y el formato del estado.
//!
//! La aplicacion usa [`Keeper`], que junta todo lo de arriba. Fuera de Windows no hace nada: las
//! actualizaciones llegan con el sistema.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

#[cfg(windows)]
mod activate;
#[cfg(windows)]
mod env;
#[cfg(windows)]
mod files;
mod keeper;
#[cfg(windows)]
mod prepare;
#[cfg(all(windows, feature = "ensayo"))]
mod rehearsal;
#[cfg(windows)]
mod start;
#[cfg(windows)]
mod state;

#[cfg(windows)]
pub use activate::activate;
#[cfg(windows)]
pub(crate) use env::Lock;
#[cfg(windows)]
pub use env::{Env, Free, Step};
pub use keeper::{Keeper, mark_resume, resumes, take_resume};
#[cfg(windows)]
pub use keeper::{activation, rehearse};
#[cfg(windows)]
pub use prepare::{Handover, Prepared, Refused, Trial, prepare, ready};
#[cfg(all(windows, feature = "ensayo"))]
pub use rehearsal::{program_version, shown_version};
#[cfg(windows)]
pub use start::{Startup, started_well, startup};
#[cfg(windows)]
pub use state::{Build, Failed, Notice, Phase, State, TRIALS};

/// Con lo que se lanza la nueva para ver que arranca: perfil desechable, sin red, un renderizador, una
/// pagina interna y salir con 0.
pub const TRIAL_FLAG: &str = "--ensayo";
/// Con lo que se lanza la que va a ocupar el sitio de `sillar.exe`.
pub const ACTIVATE_FLAG: &str = "--activar";

/// Si esto es una compilacion de ensayo: sus ventanas no se muestran.
pub const REHEARSAL: bool = cfg!(all(windows, feature = "ensayo"));

/// La version de este programa. En una compilacion de ensayo la dice su sello.
#[cfg(not(all(windows, feature = "ensayo")))]
pub fn program_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Como se ensena en «Acerca de».
#[cfg(not(all(windows, feature = "ensayo")))]
pub fn shown_version() -> String {
    program_version().into()
}
