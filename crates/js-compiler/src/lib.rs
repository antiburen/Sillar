//! Compilador del motor JavaScript: del arbol sintactico de sillar-js-syntax a bytecode, con ambitos,
//! capturas de closures, constantes y tablas de excepciones.
//!
//! Interno de sillar-js: los integradores usan `sillar-js`.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

// Modulos de sillar-js-base y sillar-js-syntax con sus rutas de siempre (`crate::ast`...).
use sillar_js_base::{numconv, value};
use sillar_js_syntax::{ast, lexer, parser};

#[doc(hidden)]
pub mod bytecode;
mod compile_expr;
mod compile_stmt;
#[doc(hidden)]
pub mod compiler;
