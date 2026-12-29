//! Cliente de Wayland en Rust seguro y sin E/S propia: quien lo usa le entrega los bytes y descriptores que
//! llegan del compositor, envia los que [`Client::output`] tiene pendientes y pone la memoria compartida
//! ([`Platform`]). El compositor es dato ajeno: un mensaje que no cuadra cierra la conexion, sin panico.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod client;
mod conn;
mod cursor;
mod data;
mod export;
#[cfg(any(test, feature = "pruebas"))]
pub mod fake;
pub mod formats;
mod headless;
mod input;
mod lock;
mod popup;
pub mod proto;
mod scale;
#[cfg(test)]
mod tests;
mod text;
mod window;
pub mod wire;
pub mod xcursor;

pub use client::{Client, Event, MAX_GLOBALS, MAX_KEYMAP, MAX_OUTPUTS, Output, Platform};
pub use conn::{MAX_OBJECTS, MAX_OUTPUT, MAX_QUEUED_FDS};
pub use cursor::Shape;
pub use data::{Contents, Fetch, Flavor, MAX_MIME, MAX_MIME_TYPES, MAX_TEXT, MAX_TRANSFERS, Selection};
pub use export::MAX_HANDLE;
pub use input::{Area, Button, HitTest, MAX_REGIONS, edge};
pub use scale::{MAX_SCALE, UNIT};
pub use text::{Ime, MAX_SURROUNDING};
pub use window::{Attributes, Info, MAX_BUFFER_BYTES, MAX_SIDE, Rect, State};
pub use xcursor::CursorImage;

use std::fmt;
use std::io;

/// Por que se ha roto o no se ha podido abrir la conexion.
#[derive(Debug)]
pub enum Error {
    /// El compositor ha mandado algo que el protocolo no permite, o ha pasado un tope.
    Protocol(&'static str),
    /// `wl_display.error`: el compositor dice que hemos hecho algo mal.
    Server { object: u32, code: u32, message: String },
    /// Falta algo sin lo que no se puede abrir una ventana.
    Unsupported(&'static str),
    /// El sistema no ha dado memoria o no ha dejado leer un descriptor.
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Protocol(what) => write!(f, "protocolo de Wayland: {what}"),
            Error::Server { object, code, message } => write!(f, "el compositor corta (objeto {object}, codigo {code}): {message}"),
            Error::Unsupported(what) => write!(f, "el compositor no basta: {what}"),
            Error::Io(e) => write!(f, "Wayland: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Error {
        Error::Io(e)
    }
}

impl From<Error> for io::Error {
    fn from(e: Error) -> io::Error {
        let kind = match e {
            Error::Io(e) => return e,
            Error::Unsupported(_) => io::ErrorKind::Unsupported,
            Error::Protocol(_) | Error::Server { .. } => io::ErrorKind::InvalidData,
        };
        io::Error::new(kind, e.to_string())
    }
}
