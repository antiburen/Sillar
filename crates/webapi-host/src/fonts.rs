//! Las fuentes que cargan los scripts de un contexto sin hojas de estilo, el de un worker
//! (`self.fonts`, `FontFace`): solo las usan sus lienzos. Cada [`crate::host::Host`] que las
//! tiene las da con [`crate::host::Host::script_fonts`].

use crate::canvas_api::{CanvasBackend, FontSpec};
use crate::host::{FontFaceEntry, FontProgress, RequestId};

/// Lo que llega de una descarga.
pub enum FontResponse<'a> {
    /// La cabecera: si el estado sirve.
    Status(bool),
    Data(&'a [u8]),
    /// El final: si la descarga acabo bien.
    Done(bool),
}

/// Una descarga por iniciar: la de `face`, en `url` (relativa a la base del script).
pub struct FontDownload {
    pub face: usize,
    pub url: String,
}

pub trait ScriptFonts {
    fn create(&mut self, css: &str) -> Option<usize>;
    fn binary(&mut self, css: &str, bytes: &[u8]) -> Option<usize>;
    fn status(&mut self, key: usize) -> &'static str;
    fn add(&mut self, key: usize, added: bool) -> bool;
    /// Pone el descriptor CSS `name` de la cara `key` a `value`, que ya cumple su gramatica.
    fn describe(&mut self, key: usize, name: &str, value: &str);
    fn load(&mut self, key: usize);
    fn check(&mut self, font: &str, text: &str) -> Option<bool>;
    fn load_matching(&mut self, font: &str, text: &str) -> Option<Vec<usize>>;
    fn faces(&mut self) -> Vec<FontFaceEntry>;
    fn loading(&self) -> bool;
    fn progress(&mut self) -> FontProgress;
    fn canvas_text(&mut self, font: &FontSpec, text: &str);
    /// Un lienzo que mide y pinta con estas fuentes.
    fn canvas_backend(&mut self) -> Option<Box<dyn CanvasBackend>>;
    /// Las descargas que hay que iniciar desde la ultima llamada.
    fn downloads(&mut self) -> Vec<FontDownload>;
    /// La descarga de `face` salio como `id`; `None`: no salio.
    fn started(&mut self, face: usize, id: Option<RequestId>);
    /// Lo que llega de la peticion `id`; `false` si no es de una fuente.
    fn response(&mut self, id: RequestId, part: FontResponse<'_>) -> bool;
    /// Algo cambio de estado desde la ultima llamada: hay que avisar a los scripts.
    fn take_progressed(&mut self) -> bool;
}
