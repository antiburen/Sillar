//! API JS de WebAssembly (`WebAssembly.Module`, `Instance`, `Memory`, `Table`, `Global`, `Tag`,
//! `Exception`, `compile`, `instantiate`, `validate` y las versiones `Streaming`) sobre `sillar-wasm`.
//!
//! Interno de sillar-webapi: el nucleo lo llama por sus enganches (`areas`) y la fachada lo registra.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]
#![allow(clippy::type_complexity, clippy::too_many_arguments)]

// Modulos del nucleo con sus rutas de siempre (`crate::cx`...).
use sillar_webapi_core::{bind, cx, scripts};

#[doc(hidden)]
pub mod wasm;
