//! Cliente de D-Bus en Rust seguro y solo lo que se usa: el formato de los mensajes, la conexion con el bus de
//! sesion y tres portales del escritorio (ajustes, inhibir el reposo y elegir archivos), y el reproductor del panel de medios
//! (MPRIS). No abre sockets: quien lo usa entrega uno
//! ya conectado ([`Read`](std::io::Read) y [`Write`](std::io::Write)), con sus plazos puestos. Lo que llega es
//! dato ajeno: un mensaje que no cuadra es un error, sin panico.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod address;
mod chooser;
mod conn;
#[cfg(any(test, feature = "pruebas"))]
pub mod fake;
mod message;
mod mpris;
mod portal;
#[cfg(test)]
mod tests;
mod wire;

pub use address::{Address, session_addresses};
pub use chooser::{FileChooser, FileKind, FileRequest, MAX_CHOSEN};
pub use conn::{Conn, MAX_PENDING};
pub use message::{Kind, Message};
pub use mpris::{Order, PLAYER_PATH, Player, Track, publish};
pub use portal::{Appearance, INHIBIT_IDLE, INHIBIT_SUSPEND, Inhibitor, Settings};
pub use wire::{MAX_DEPTH, MAX_MESSAGE, MAX_VALUES, Value};

use std::fmt;
use std::io;

/// Un mensaje que la especificacion no permite o que pasa un tope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Malformed(pub &'static str);

impl fmt::Display for Malformed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "mensaje de D-Bus: {}", self.0)
    }
}

impl std::error::Error for Malformed {}

impl From<Malformed> for io::Error {
    fn from(e: Malformed) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, e)
    }
}
