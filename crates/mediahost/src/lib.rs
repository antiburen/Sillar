//! El lado del navegador de lo que se reproduce: los reproductores del proceso de medios y la
//! descarga por rangos de lo que reproducen ([`media`]), la mezcla del audio de las pestanas
//! ([`mixer`]), la salida de sonido de Linux (`sound`) y lo que se recuerda de los formatos de la GPU
//! ([`gpu_memory`]).
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod blob;
pub mod gpu_memory;
pub mod media;
pub mod mediastream;
pub mod mixer;
#[cfg(all(target_os = "linux", feature = "pruebas"))]
#[doc(hidden)]
pub mod private_sound_server;
/// La salida de sonido de Linux, publica solo para probarla contra un servidor de verdad.
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub mod sound;
pub use blob::{Blob, OpenAt};
