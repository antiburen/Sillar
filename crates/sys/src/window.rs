//! Ventanas, eventos, dialogos del sistema y portapapeles. En Linux todavia no hay: no se puede
//! crear un bucle de eventos ni una ventana, y lo demas contesta «no disponible».

mod data;
mod types;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

pub use data::{PanelButton, PanelState};
pub use types::*;
