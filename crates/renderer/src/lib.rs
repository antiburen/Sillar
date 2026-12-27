//! Proceso renderer del navegador, en sandbox: motores de las paginas, compositor y fuentes. Ver
//! [`renderer`]. Tambien la identidad que lee del entorno ([`identity`]).
//!
//! No depende, ni indirectamente, de la red, el broker, el perfil ni los procesos de medios o de GPU
//! (`prohibido sillar-renderer` en `pruebas/capas.txt`). `sillar` lo reexporta como `sillar::renderer`
//! y lo arranca desde `main_entry`.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

// Textos de la interfaz con su ruta de siempre (`crate::strings`).
use sillar_strings as strings;

mod abandon;
mod area;
mod capture;
mod clipboard;
mod codecs;
pub mod compositor;
mod devices;
mod drag;
pub mod engine;
mod files;
pub mod fonts;
mod formats;
mod history;
pub mod identity;
mod idle_gc;
mod jar;
pub mod media;
mod outbox;
mod page_copy;
mod page_ctx;
mod passkeys;
pub mod pdf_view;
pub mod provisional;
pub mod renderer;
mod tab_walk;
mod translate;
pub mod wasm_memory;
