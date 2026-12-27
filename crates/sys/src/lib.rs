//! Llamadas al sistema operativo: FFI propia tras APIs seguras (uno de los crates con unsafe).
//!
//! Lo que un modulo tiene de cada sistema esta en `modulo/windows.rs` y `modulo/linux.rs`. `sandbox`
//! es distinto todavia: en Linux es `launch_linux.rs`, un sustituto que no lanza ni aisla nada.
pub mod alloc;
pub mod crypto;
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
pub mod replace;
#[cfg(windows)]
pub mod sandbox;
#[cfg(target_os = "linux")]
#[path = "launch_linux.rs"]
pub mod sandbox;
#[cfg(target_os = "linux")]
mod sandbox_linux;
pub mod scratch;
pub mod system;
pub mod time;
pub mod tls;
#[cfg(windows)]
mod w32;
pub mod wait;
pub mod window;
