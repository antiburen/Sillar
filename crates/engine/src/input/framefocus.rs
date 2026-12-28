//! El teclado en los documentos en blanco de los marcos. Con el foco en el elemento de uno, lo que
//! se teclea, la composicion y las ordenes de editar las atiende su documento, con el mismo codigo
//! que las de la pagina (ver `input/frame.rs`). Quien tiene el foco lo deciden las ventanas
//! (`sillar-webapi-frames`); al bajar se copia de ellas.

use crate::host::InputEvent;
use crate::page::Doc;
use crate::view::View;
use sillar_dom::NodeId;
use sillar_webapi::FrameStep;

/// El elemento con foco de un documento y su seleccion, segun su ventana.
pub(crate) type FrameState = (Option<NodeId>, Option<((NodeId, u32), (NodeId, u32))>);

impl Doc {
    /// El documento en blanco que muestra el marco `n` del que se atiende, con la vista hecha.
    pub(crate) fn blank_frame(&mut self, n: NodeId) -> Option<FrameStep> {
        let frame = self.dom.doc().element(n).is_some_and(|e| e.is_html("iframe") || e.is_html("frame"));
        if !frame || self.view.blank.elsewhere.contains(&n) {
            return None;
        }
        // Uno vacio que nadie ha medido ni pintado aun no tiene vista, y puede tener oyentes.
        let document = match self.view.frames.get(&n) {
            Some(c) => c.0,
            None => self.js(move |w| w.frame_for_input(n)).flatten()?,
        };
        Some(FrameStep { element: n, document })
    }

    /// Si `event` es del teclado y el foco esta en un marco en blanco, lo atiende su documento. Si
    /// con el tabulador se sale de el, sigue este desde el marco.
    pub(crate) fn frame_keys(&mut self, host: &mut dyn crate::host::Host, event: &InputEvent) -> bool {
        let typed = matches!(
            event,
            InputEvent::KeyDown { .. }
                | InputEvent::KeyUp { .. }
                | InputEvent::Text(_)
                | InputEvent::ImePreedit { .. }
                | InputEvent::ImeCommit(_)
                | InputEvent::ImeEnd
                | InputEvent::ImeDelete { .. }
        );
        if !typed {
            return false;
        }
        let Some(step) = self.view.ui.focus.and_then(|n| self.blank_frame(n)) else { return false };
        let handled = self.in_frame(step, |d| d.handle_input(host, event));
        if let Some(forward) = self.input.tab_out.take() {
            self.tab_from(Some(step.element), forward);
        }
        handled
    }

    /// Pone en la vista del documento de un marco, a la que se acaba de bajar, su foco y su
    /// seleccion: un script pudo cambiarlos.
    pub(crate) fn frame_state(&mut self, (focus, selection): FrameState) {
        if focus != self.view.ui.focus {
            let visible = focus.is_some_and(|n| self.kind(n).is_some_and(crate::forms::Kind::is_text));
            self.view.set_focus(self.dom.doc(), focus, visible);
        }
        self.pull_selection(selection);
    }
}

impl View {
    /// Un script del documento de un marco movio su foco.
    pub(crate) fn blank_focus_changed(&mut self, doc: &sillar_dom::Document, node: Option<NodeId>) {
        let visible = node.is_some_and(|n| self.shared.forms.borrow().kind(n).is_some_and(crate::forms::Kind::is_text));
        self.set_focus(doc, node, visible);
    }
}
