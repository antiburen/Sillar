//! Lo del escritorio que no necesita ni `unsafe` ni `sillar-sys`: las ventanas (sus tipos y, en Linux, el
//! cliente de Wayland), donde estan los sockets del compositor y del bus de sesion, los archivos que nombra la
//! configuracion del usuario, los ajustes del escritorio, sus portales y su panel de medios. Fuera de Linux
//! solo estan los tipos de las ventanas.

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
pub mod window;

#[cfg(target_os = "linux")]
pub use files::{compose, read_data, wayland_socket};
