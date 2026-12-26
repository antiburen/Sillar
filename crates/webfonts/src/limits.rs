//! Limites de las fuentes web de una pagina.

/// Caras `@font-face` que un documento puede declarar. Declararlas es barato (una familia grande,
/// repartida por `unicode-range`, trae mas de cien por cada peso); las que pasan no cuentan.
pub const MAX_WEB_FONTS: usize = 4096;
/// Caras cargadas o cargandose a la vez, que son las que cuestan memoria: la que pasa falla.
pub const MAX_LOADED_FONTS: usize = 512;
/// Rangos de `unicode-range` que se indexan por familia y peso (la mayor familia real pasa de
/// largo sin llegar): una cara que ya no cabe vale para cualquier caracter.
pub const MAX_GROUP_RANGES: usize = 1 << 18;
/// Caras que pueden crear los scripts con `new FontFace(...)`.
pub const MAX_SCRIPT_FONT_FACES: usize = 128;
/// Bytes descargados de una fuente web.
pub const MAX_FONT_BYTES: usize = 16 << 20;
/// Bytes de todas las fuentes web de la pagina, ya descomprimidas.
pub const FONT_BUDGET: usize = 64 << 20;
/// Tope de los porcentajes de `size-adjust` y de las medidas sustituidas, en veces (100 = 10000%).
pub const MAX_FACE_FACTOR: f32 = 100.0;
/// Rasgos o ejes que se toman de un descriptor `font-feature-settings` o `font-variation-settings`.
pub const MAX_FACE_SETTINGS: usize = 64;
