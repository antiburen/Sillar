//! Proceso de medios del navegador: decodificadores del sistema (Media Foundation; en Linux, los
//! propios) sobre datos hostiles, en su propio proceso aislado. Ver [`media`].
//!
//! Interno del navegador: `sillar` lo reexporta como `sillar::media` y arranca el proceso.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod codec;
/// Flujos H.264 escritos a mano para las pruebas, tambien las del navegador.
#[doc(hidden)]
pub mod h264_by_hand;
#[doc(hidden)]
pub use sillar_vp8::by_hand as vp8_by_hand;
pub mod media;
#[cfg(target_os = "linux")]
mod own;
mod soft;
