//! Proceso de medios del navegador: decodificadores del sistema (Media Foundation) sobre datos
//! hostiles, en su propio proceso aislado. Ver [`media`].
//!
//! Interno del navegador: `rsmium` lo reexporta como `rsmium::media` y arranca el proceso.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod codec;
/// Flujos H.264 escritos a mano para las pruebas, tambien las del navegador.
#[doc(hidden)]
pub mod h264_by_hand;
pub mod media;
