//! Lo que un lector de pantalla pide a Windows: proveedores de UI Automation que contestan desde una
//! foto del arbol de `sillar-a11y`. [`Uia`] es la implementacion de [`sillar_a11y::Platform`] de una
//! ventana; mientras nadie pregunta no crea objetos, no copia el arbol ni carga la biblioteca.
//!
//! Las preguntas llegan por hilos de UI Automation: leen una foto inmutable y las acciones salen por
//! el canal de [`sillar_a11y::ActionSink`]. Nada de lo publico puede causar comportamiento indefinido.
#![cfg(windows)]

mod events;
mod identity;
#[forbid(unsafe_code)]
mod ids;
#[forbid(unsafe_code)]
mod model;
mod platform;
mod provider;
mod win;

#[cfg(test)]
mod tests;

pub use identity::{PROGRAM_NAME, WEB_FRAMEWORK_ID};
pub use platform::Uia;
