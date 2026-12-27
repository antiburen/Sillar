//! Lo que los scripts avisan de un elemento: sus pistas de texto y el fotograma que esperan.

use super::Medias;
use sillar_dom::{Document, NodeId};
use sillar_media::shared::Control;

impl Medias {
    /// Las pistas de texto de `n` cambiaron (desde un script).
    pub fn tracks_changed(&mut self, doc: &Document, n: NodeId) {
        if let Some(m) = self.entry(doc, n) {
            m.tracks_dirty = true;
        }
    }

    /// Un script espera el siguiente fotograma de `n`.
    pub fn frame_requested(&mut self, doc: &Document, n: NodeId) {
        if let Some(m) = self.entry(doc, n) {
            m.frame_wait.get_or_insert_with(|| m.control.as_ref().map_or(0, Control::frame_seq));
        }
    }
}
