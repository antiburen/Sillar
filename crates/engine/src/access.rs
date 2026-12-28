//! Lo que el motor presta al arbol de accesibilidad (`sillar-engine-a11y`). Solo lo llama quien
//! incrusta el motor: la pagina no llega aqui y sin llamadas no se calcula nada.

use crate::Page;
use sillar_engine_a11y::{Computed, DefaultNames, Source};

impl Page {
    fn accessibility<T>(&mut self, read: impl FnOnce(Source) -> T) -> Option<T> {
        let d = self.doc.as_mut()?;
        d.flush();
        let doc = d.dom.doc();
        let forms = d.view.shared.forms.borrow();
        let names = DefaultNames {
            submit: sillar_strings::SUBMIT_BUTTON.get(),
            reset: sillar_strings::RESET_BUTTON.get(),
            details: sillar_strings::DETAILS_SUMMARY.get(),
        };
        let modal = d.view.modal_dialog(doc);
        Some(read(Source { doc, styles: &d.view.styles, layout: &d.view.layout, forms: &forms, modal, focus: d.view.ui.focus, names }))
    }

    /// El arbol de accesibilidad entero del documento.
    pub fn accessibility_tree(&mut self) -> Vec<sillar_a11y::Change> {
        self.accessibility(sillar_engine_a11y::tree).unwrap_or_default()
    }

    /// Los cambios para quien escucha, que guarda `memory` entre llamadas.
    pub fn accessibility_changes(&mut self, memory: &mut sillar_engine_a11y::Memory) -> Vec<sillar_a11y::Change> {
        self.accessibility(|src| memory.update(src)).unwrap_or_default()
    }

    /// Solo para el corredor de pruebas (`get_computed_role` y `get_computed_label`).
    #[doc(hidden)]
    pub fn computed_accessibility(&mut self, path: &[Option<usize>]) -> Computed {
        self.accessibility(|src| sillar_engine_a11y::computed_at(src, path)).unwrap_or_default()
    }
}
