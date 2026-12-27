//! Llamadas al sistema operativo: FFI propia tras APIs seguras (uno de los crates con unsafe).
//!
//! Lo que un modulo tiene de cada sistema esta en `modulo/windows.rs` y `modulo/linux.rs`. Los que
//! llevan `cfg(windows)` aqui solo existen en Windows todavia; `crypto` y `sandbox` tienen en Linux
//! un sustituto que contesta que no.
pub mod alloc;
#[cfg(windows)]
pub mod crypto;
#[cfg(target_os = "linux")]
#[path = "crypto_linux.rs"]
pub mod crypto;
pub mod gamepad;
#[cfg(windows)]
pub mod ipc;
pub mod location;
#[cfg(windows)]
pub mod media;
pub mod memory;
#[cfg(windows)]
pub mod net;
#[cfg(windows)]
pub mod power;
pub mod process;
pub mod replace;
#[cfg(windows)]
pub mod sandbox;
#[cfg(target_os = "linux")]
#[path = "sandbox_linux.rs"]
pub mod sandbox;
#[cfg(windows)]
pub mod scratch;
pub mod sensors;
pub mod speech;
pub mod system;
pub mod time;
#[cfg(windows)]
pub mod tls;
#[cfg(windows)]
mod w32;
pub mod wait;
pub mod webauthn;
#[cfg(windows)]
pub mod window;
#[cfg(windows)]
mod winrt;
