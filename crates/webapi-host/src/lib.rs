//! Lo que sillar-webapi pide al integrador y no necesita JavaScript: el rasgo `Host` y sus tipos,
//! el contrato del lienzo 2D con su rasterizador (`CanvasBackend`, comandos y trazados) y el del
//! contexto WebGL con el proceso de GPU (`WebGlBackend`).
//!
//! Interno de sillar-webapi: los integradores usan `sillar-webapi`, que lo reexporta todo.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]
// Los mismos permisos de clippy que sillar-webapi, de donde salen estos archivos.
#![allow(clippy::type_complexity, clippy::too_many_arguments)]

// Nombres que `host` usa desde la raiz (`crate::CanvasBackend`...), como en sillar-webapi.
use canvas_api::{Bitmap, CanvasBackend, ImageSource};
use gl_backend::WebGlBackend;

#[doc(hidden)]
pub mod canvas_api;
#[doc(hidden)]
pub mod canvas_path;
/// Camara y microfono: los tipos de `Host::capture_send`.
pub mod capture;
/// Lo que la pagina pide a los decodificadores de video del integrador.
pub mod codecs;
/// Claves de acceso (WebAuthn): los tipos de `Host::credentials_send`.
pub mod credentials;
/// Content Security Policy: politicas y comparacion de fuentes.
pub mod csp;
/// Dispositivos del equipo: los tipos de `Host::device_send`.
pub mod devices;
/// Archivos elegidos por el usuario y los bytes de un `Blob`.
pub mod files;
/// Las fuentes propias de un worker.
pub mod fonts;
pub mod fsaccess;
#[doc(hidden)]
pub mod gl_backend;
/// Historial de sesion como lo ve un documento (`history` y Navigation API).
pub mod history;
#[doc(hidden)]
pub mod host;
/// Estimacion de la calidad de la red para `navigator.connection`.
pub mod netinfo;
#[doc(hidden)]
pub mod noise;
pub mod pending_input;
pub mod timeline;
pub mod view_transition;
