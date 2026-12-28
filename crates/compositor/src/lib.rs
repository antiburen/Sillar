//! Solo para pruebas (caracteristica `pruebas`): el compositor de mentira de `sillar-wayland`, portandose
//! como un escritorio, atendiendo en un socket con nombre para lo que lanza el programa entero.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

#[cfg(all(target_os = "linux", feature = "pruebas"))]
mod server;
#[cfg(all(target_os = "linux", feature = "pruebas"))]
pub use server::{Compositor, Fake, Memory, Request, Script, Seen, serve};
