//! Frente del motor JavaScript: analizador lexico, arbol sintactico, analizador con errores
//! tempranos y expresiones regulares (analisis y motor de busqueda con presupuesto de pasos).
//!
//! Interno de sillar-js: los integradores usan `sillar-js`.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]
// `to_*` como en sillar-js; `next` y `new` siguen el analizador, no los rasgos de `std` (el aviso
// solo salta porque lo interno de sillar-js ya no es `pub(crate)`).
#![allow(clippy::wrong_self_convention, clippy::should_implement_trait, clippy::new_without_default)]

// Modulos de sillar-js-base con sus rutas de siempre (`crate::value`...).
use sillar_js_base::{bigint, numconv, strings, value};
use sillar_unicode as unicode;

#[doc(hidden)]
pub mod ast;
#[doc(hidden)]
pub mod lexer;
#[doc(hidden)]
pub mod parser;
#[doc(hidden)]
pub mod regexp;
mod regexp_strings;

#[cfg(test)]
mod parser_tests;
