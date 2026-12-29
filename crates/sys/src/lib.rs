//! Llamadas al sistema operativo: FFI propia tras APIs seguras (uno de los crates con unsafe).
//!
//! Lo que un modulo tiene de cada sistema esta en `modulo/windows.rs` y `modulo/linux.rs`. `sandbox`
//! es en Linux otro archivo, `sandbox_linux.rs`, sobre `sillar-sys-jail`.
pub mod alloc;
pub mod console;
pub mod crypto;
#[cfg(target_os = "linux")]
mod display;
/// El bus de sesion de mentira, con su portal, para las pruebas de extremo a extremo.
#[cfg(all(target_os = "linux", feature = "pruebas"))]
pub use sillar_dbus as fake_portal;
#[cfg(windows)]
pub mod install;
pub mod ipc;
pub mod links;
pub mod media;
pub mod memory;
pub mod net;
pub mod power;
pub mod process;
pub mod random;
#[cfg(windows)]
pub mod sandbox;
#[cfg(target_os = "linux")]
#[path = "sandbox_linux.rs"]
pub mod sandbox;
#[cfg(target_os = "linux")]
mod sandbox_watch;
pub mod scratch;
#[cfg(target_os = "linux")]
pub mod secret;
#[cfg(target_os = "linux")]
pub mod sound;
pub mod system;
pub mod terminal;
pub mod time;
pub mod tls;
#[cfg(windows)]
mod w32;
pub mod wait;
pub mod window;
