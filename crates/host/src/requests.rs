//! Lo que las paginas piden al navegador y se decide aqui, con su origen y sus permisos: llaves de
//! acceso, portapapeles, camara y microfono, dialogos y autorrelleno.

pub(crate) mod autofill;
pub mod capture;
pub(crate) mod clipboard;
pub(crate) mod dialogs;
pub mod passkeys;
mod video_decoder;
