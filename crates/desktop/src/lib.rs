//! Lo de las ventanas de Linux que no necesita ni `unsafe` ni los tipos de `sillar-sys`: donde estan los sockets
//! del compositor y del bus de sesion, los archivos que nombra la configuracion del usuario, los ajustes del
//! escritorio, sus portales y su panel de medios. Fuera de Linux esta vacio.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

#[cfg(target_os = "linux")]
pub mod bus;
#[cfg(target_os = "linux")]
mod files;
#[cfg(target_os = "linux")]
pub mod media;
#[cfg(target_os = "linux")]
pub mod portal;
#[cfg(target_os = "linux")]
pub mod user;

#[cfg(target_os = "linux")]
pub use files::{compose, read_data, wayland_socket};
