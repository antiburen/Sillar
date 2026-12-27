//! La FFI cruda que comparten los crates que hablan con Windows (uno de los crates con unsafe): tipos y kernel32,
//! la carga de DLL de System32 y la base COM. Solo dependen de el los crates de la lista de `cargo x comprobar`, para
//! que ni punteros ni handles crudos formen parte de la API de `sillar-sys`.

#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]

pub mod com;
pub mod k32;
mod library;
pub mod w32;

pub use library::SystemLibrary;
