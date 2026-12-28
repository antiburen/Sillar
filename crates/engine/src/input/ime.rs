//! Composicion con IME (UI Events, Input Events 2): `compositionstart`, y por cada texto
//! `compositionupdate`, `beforeinput` e `input`; con el definitivo, `textInput` y `compositionend`.

use super::{MAX_COMPOSITION, truncate};
use crate::forms::{self, Kind};
use crate::hooks::DomEvent;
use crate::page::Doc;
use crate::view::View;
use sillar_dom::NodeId;
use sillar_editing::ime::beside;

impl Doc {
    /// El texto provisional de la composicion o, con `done`, el definitivo.
    pub(super) fn ime(&mut self, text: &str, cursor: Option<usize>, done: bool) {
        self.composition_left();
        let going = self.input.composing.is_some();
        // Un texto definitivo sin composicion es teclear.
        if let Some(n) = self.editing() {
            if going || !done && !text.is_empty() {
                self.compose_field(n, truncate(text, MAX_COMPOSITION), cursor, done);
            } else if done {
                self.insert(n, text);
            }
        } else if self.editing_root().is_some() || self.edit_context_host().is_some() {
            let text = truncate(text, MAX_COMPOSITION).to_string();
            if going || !done && !text.is_empty() {
                self.input.composing = self.view.ui.focus.filter(|_| !done);
                self.user_compose(Some(text), done, cursor);
            } else if done {
                self.user_edit("insertText", Some(text), None, None);
            }
        }
    }

    fn compose_field(&mut self, n: NodeId, text: &str, cursor: Option<usize>, done: bool) {
        if self.input.composing.is_none() {
            self.input.composing = Some(n);
            let selected = self.view.shared.forms.borrow().get(n).map_or_else(String::new, |c| c.edit.selected().to_string());
            self.dispatch(n, DomEvent::Composition("compositionstart", selected));
        }
        self.dispatch(n, DomEvent::Composition("compositionupdate", text.to_string()));
        self.dispatch(n, DomEvent::BeforeInput(text.to_string(), "insertCompositionText"));
        let max = forms::max_length(self.dom.doc(), n);
        let shown = self.view.shared.forms.borrow_mut().get_mut(n).map(|c| c.edit.compose(text, cursor, done, max)).unwrap_or_default();
        if done && !shown.is_empty() {
            self.dispatch(n, DomEvent::TextInput(shown.clone()));
        }
        self.after_edit_as(n, true, DomEvent::Inserted(shown, "insertCompositionText"));
        if done {
            self.input.composing = None;
            self.dispatch(n, DomEvent::Composition("compositionend", text.to_string()));
        }
    }

    /// El metodo de entrada pide borrar junto a la seleccion, que se queda como esta (Input Events 2:
    /// `deleteContentForward` y `deleteContentBackward`). De una contrasena, nada.
    pub(super) fn ime_delete(&mut self, before: usize, after: usize) {
        self.composition_left();
        // Primero lo de detras: asi lo de delante sigue donde estaba.
        for (bytes, back, kind) in [(after, false, "deleteContentForward"), (before, true, "deleteContentBackward")] {
            if bytes == 0 {
                continue;
            }
            if let Some(n) = self.editing() {
                if !self.view.about(self.dom.doc(), n).password && self.dispatch(n, DomEvent::BeforeInput(String::new(), kind)) {
                    let changed = self.view.shared.forms.borrow_mut().get_mut(n).is_some_and(|c| c.edit.delete_beside(bytes, back));
                    self.after_edit_as(n, changed, DomEvent::Input(kind));
                }
            } else if let Some(s) = self.view.selection.filter(|_| self.editing_root().is_some() && self.edit_context_host().is_none()) {
                let doc = self.dom.doc();
                let Some((range, kept)) = beside(doc, s, bytes, back).filter(|_| !self.view.about(doc, s.focus.node).password) else { continue };
                let length = |d: &sillar_dom::Document| d.get(s.focus.node).and_then(|n| n.as_text()).map(str::len);
                let was = length(doc);
                self.user_edit(kind, None, None, Some(range));
                // Lo elegido sigue elegido, si de verdad se ha quitado algo.
                if s.anchor != s.focus && length(self.dom.doc()) < was {
                    self.user_select(Some(kept));
                }
            }
        }
    }

    /// El IME cerro la composicion sin dar un texto definitivo: se cancela.
    pub(super) fn ime_end(&mut self) {
        self.composition_left();
        if let Some(n) = self.editing() {
            if self.view.shared.forms.borrow().get(n).is_some_and(|c| c.edit.preedit().is_some()) {
                self.compose_field(n, "", None, false);
            }
            if self.input.composing.take().is_some() {
                self.dispatch(n, DomEvent::Composition("compositionend", String::new()));
            }
        } else if self.editing_root().is_some() || self.edit_context_host().is_some() {
            self.input.composing = None;
            self.user_compose(Some(String::new()), true, None);
        } else {
            // Ya no hay donde escribir (se quito el `editContext`): no queda composicion.
            self.input.composing = None;
        }
    }

    /// El foco ya no esta en quien componia (lo movio un script).
    pub(crate) fn composition_left(&mut self) {
        if self.input.composing.is_some_and(|n| self.view.ui.focus != Some(n)) {
            self.end_composition();
        }
        // Y la que se quedara en un marco en blanco que ya no tiene el teclado.
        for step in self.frame_steps(composing_inside) {
            if self.view.ui.focus != Some(step.element) {
                self.in_frame(step, Doc::end_composition);
            }
        }
    }

    /// Acaba la composicion en curso dejando escrito lo que habia, como Chrome al cambiar el foco.
    pub(crate) fn end_composition(&mut self) {
        for step in self.frame_steps(composing_inside) {
            self.in_frame(step, Doc::end_composition);
        }
        let Some(n) = self.input.composing.take() else { return };
        if self.kind(n).is_some_and(Kind::is_text) {
            let kept = self.view.shared.forms.borrow_mut().get_mut(n).map(|c| c.edit.keep_preedit()).unwrap_or_default();
            self.dispatch(n, DomEvent::Composition("compositionend", kept));
        } else {
            self.user_compose(None, true, None);
        }
    }
}

/// Hay una composicion a medias en el documento de esta vista o en alguno de dentro.
pub(crate) fn composing_inside(v: &View) -> bool {
    v.frame_input.as_ref().is_some_and(|i| i.composing.is_some()) || v.frames.values().any(|f| composing_inside(&f.1))
}
