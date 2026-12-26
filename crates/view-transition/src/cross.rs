//! Transiciones entre documentos (css-view-transitions-2): lo que el que se va deja capturado para
//! el que llega. No sale del proceso.

use crate::{Named, Shot};
use std::time::Duration;

/// Lo que se espera a que el documento que llega lo use, como Chrome.
pub const INBOUND_TIMEOUT: Duration = Duration::from_secs(4);
/// Pixeles de las cajas capturadas, sumados: con mas, no hay transicion.
pub const MAX_CAPTURE_PIXELS: f32 = 16.0 * 1024.0 * 1024.0;
/// Memoria de una captura, como mucho.
pub const MAX_CAPTURE_BYTES: usize = 64 << 20;

/// Las imagenes de antes, con sus nombres, y el tamano del viewport en que se sacaron.
pub struct Captured {
    /// El origen del documento que se va, serializado: solo vale para otro del mismo.
    pub origin: String,
    pub viewport: (f32, f32),
    pub old: Vec<(Named, Shot)>,
}

impl Captured {
    pub(crate) fn new(viewport: (f32, f32), old: Vec<(Named, Shot)>) -> Self {
        Self { origin: String::new(), viewport, old }
    }

    /// Memoria de sus listas de pintado, imagenes incluidas.
    pub fn bytes(&self) -> usize {
        self.old.iter().map(|(_, shot)| shot.list.bytes()).sum()
    }
}
