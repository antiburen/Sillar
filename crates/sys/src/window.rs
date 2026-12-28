//! Ventanas, eventos, dialogos del sistema y portapapeles. En Linux hay ventanas sobre Wayland
//! (`sillar_desktop::window`, con la capa de `display`); lo que aun falta contesta «no disponible».

pub(crate) mod data;
mod types;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(target_os = "linux")]
pub use crate::display::*;

pub use data::{PanelButton, PanelState};
pub use types::*;
