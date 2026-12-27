//! Mapas de teclado en el formato de texto XKB, como los entrega un compositor de Wayland: [`Keymap`] los lee y
//! resuelve niveles, grupos y modificadores virtuales; [`Keyboard`] convierte las teclas en pulsaciones con su
//! tecla virtual, posicion y texto, lleva la repeticion con un reloj que se le pasa y compone con las tablas de
//! [`Compose`]. El mapa y las tablas son datos ajenos.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod compose;
mod keyboard;
mod keymap;
mod keysym;
mod lexer;
mod parse;
#[cfg(test)]
mod tests;
mod vk;

pub use compose::{
    Compose, Env, MAX_COMPOSE_DEPTH, MAX_COMPOSE_FILE, MAX_COMPOSE_INCLUDES, MAX_COMPOSE_NODES, MAX_COMPOSE_RESULT, MAX_COMPOSE_SEQUENCE, MAX_COMPOSE_TOTAL,
    Read,
};
pub use keyboard::{Keyboard, MAX_RATE, Mods, Stroke};
pub use keymap::{Keymap, Lookup};
pub use keysym::Sym;

use std::fmt;

/// Bytes maximos de un mapa.
pub const MAX_TEXT: usize = 1 << 20;

/// Los modificadores reales, con los bits de `wl_keyboard.modifiers`.
pub mod mask {
    pub const SHIFT: u32 = 1;
    pub const LOCK: u32 = 2;
    pub const CONTROL: u32 = 4;
    pub const MOD1: u32 = 8;
    pub const MOD2: u32 = 16;
    pub const MOD3: u32 = 32;
    pub const MOD4: u32 = 64;
    pub const MOD5: u32 = 128;
}

/// Por que no se ha podido leer un mapa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    /// Linea del texto; 0 si no es de una en concreto.
    pub line: u32,
    pub what: &'static str,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "mapa de teclado, linea {}: {}", self.line, self.what)
    }
}

impl std::error::Error for Error {}
