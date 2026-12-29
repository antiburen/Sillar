//! Propiedades Unicode (categorias, escrituras, propiedades binarias) y normalizacion, para quien
//! las necesite sin arrastrar el motor JavaScript. No depende de nada.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod emoji;
mod emoji_data;
mod unicode;
mod unicode_data;

pub use emoji::*;
pub use unicode::*;
