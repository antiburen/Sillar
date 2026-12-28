//! Los datos de ventanas, dialogos y portapapeles (`sillar_desktop::window`) y el dialogo de identidad, que
//! aqui lleva los metodos de cada sistema.

#[cfg(windows)]
pub use sillar_desktop::window::{Buttons, Contents, FileFilter};
pub use sillar_desktop::window::{PanelButton, PanelState, Reauth};

/// Dialogo de comprobacion de identidad.
#[derive(Debug, Clone)]
pub struct ReauthPrompt {
    pub caption: String,
    pub message: String,
}
