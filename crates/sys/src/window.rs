//! Ventanas, eventos, dialogos del sistema y portapapeles. En Linux hay ventanas sobre Wayland
//! (`display::window`); lo que aun falta contesta «no disponible».

pub(crate) mod data;
mod types;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(target_os = "linux")]
pub use crate::display::window::*;

pub use data::{PanelButton, PanelState};
pub use types::*;
