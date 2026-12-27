//! La FFI cruda que comparten los crates que hablan con el sistema (uno de los crates con unsafe): en Windows, tipos
//! y kernel32, la carga de DLL de System32 y la base COM; en Linux, lo que se usa de la libc que ya enlaza `std`.
//! Solo dependen de el los crates de la lista de `cargo x comprobar`, para que ni punteros ni handles crudos formen
//! parte de la API de `sillar-sys`.

#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]

#[cfg(windows)]
pub mod com;
#[cfg(windows)]
pub mod k32;
#[cfg(windows)]
mod library;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "linux")]
pub mod linux_jail;
#[cfg(windows)]
pub mod w32;

#[cfg(windows)]
pub use library::SystemLibrary;
