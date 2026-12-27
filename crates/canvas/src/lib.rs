//! Rasterizador del lienzo 2D (`CanvasRenderingContext2D`, `OffscreenCanvas`) sobre `sillar-gfx`: ejecuta
//! las ordenes de dibujo que le da `sillar-webapi` por `CanvasBackend`. No conoce JavaScript, la pagina ni la
//! red: la contaminacion de origen y el ruido contra huellas los decide `sillar-webapi`.
//!
//! Interno del motor: `sillar-engine` lo usa como `crate::canvas2d`.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

#[doc(hidden)]
pub mod canvas2d;
mod mix;
