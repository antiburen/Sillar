//! Propiedades Unicode (categorias, escrituras, propiedades binarias) y normalizacion, para quien
//! las necesite sin arrastrar el motor JavaScript. No depende de nada.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod unicode;
mod unicode_data;

pub use unicode::*;
