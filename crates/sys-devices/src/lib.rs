//! Voz, ubicacion, sensores, mandos y llaves de acceso del equipo: FFI propia tras APIs seguras (uno de los crates
//! con unsafe). Cada dispositivo tiene su proveedor detras de un trait, para que las pruebas pongan otro; donde el
//! sistema no lo tiene, `system()` da `None`.
pub mod gamepad;
pub mod location;
pub mod sensors;
pub mod speech;
pub mod webauthn;
#[cfg(windows)]
mod winrt;
