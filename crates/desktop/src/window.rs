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

pub use data::*;
#[cfg(target_os = "linux")]
pub use kernel::{Kernel, Memory, Received};
#[cfg(target_os = "linux")]
pub use linux::*;
pub use types::*;
