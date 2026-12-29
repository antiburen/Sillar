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

#[cfg(windows)]
static HEADLESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Sin ventana: desde aqui ninguna se ensena ni toma el foco y ningun dialogo del sistema sale.
/// (En Linux, lo mismo en `sillar_desktop::window`.)
#[cfg(windows)]
pub fn set_headless(on: bool) {
    HEADLESS.store(on, std::sync::atomic::Ordering::SeqCst);
}

/// Lo dicho a [`set_headless`].
#[cfg(windows)]
pub fn headless() -> bool {
    HEADLESS.load(std::sync::atomic::Ordering::SeqCst)
}
pub use types::*;
