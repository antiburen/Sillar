//! Limites de las fuentes web de una pagina.

/// Fuentes web por documento.
pub const MAX_WEB_FONTS: usize = 128;
/// Caras que pueden crear los scripts con `new FontFace(...)`.
pub const MAX_SCRIPT_FONT_FACES: usize = 128;
/// Bytes descargados de una fuente web.
pub const MAX_FONT_BYTES: usize = 16 << 20;
/// Bytes de todas las fuentes web de la pagina, ya descomprimidas.
pub const FONT_BUDGET: usize = 64 << 20;
