//! Las ventanas de `sillar_sys::window`: sus tipos, iguales en todos los sistemas, y en Linux el cliente de
//! Wayland que las hace, en Rust seguro. Lo que pide `unsafe` se lo da quien lo usa ([`Kernel`]).

mod data;
#[cfg(target_os = "linux")]
mod events;
#[cfg(target_os = "linux")]
mod kernel;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod panel;
mod types;

#[cfg(target_os = "linux")]
static HEADLESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Sin pantalla: se llama antes de crear nada. Las ventanas quedan en memoria, sin compositor, y lo del
/// escritorio (bus de sesion, portales, sonido) contesta que no hay sin buscarlo.
#[cfg(target_os = "linux")]
pub fn set_headless(headless: bool) {
    HEADLESS.store(headless, std::sync::atomic::Ordering::Release);
}

#[cfg(target_os = "linux")]
pub fn headless() -> bool {
    HEADLESS.load(std::sync::atomic::Ordering::Acquire)
}

pub use data::*;
#[cfg(target_os = "linux")]
pub use kernel::{Kernel, Memory, Received};
#[cfg(target_os = "linux")]
pub use linux::*;
pub use types::*;
