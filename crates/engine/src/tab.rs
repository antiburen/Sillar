//! El recorrido con el tabulador. Sin anfitrion que lo recoja, al llegar al final da la vuelta;
//! con el ([`crate::Page::tab_leaves`]), dice adonde sigue y entra en los marcos, que estan en el
//! orden del documento como los campos. A que documento va el foco lo decide el anfitrion.

use crate::forms::Kind;
use crate::frames::key;
use crate::host::TabStep;
use crate::input::Align;
use crate::page::Doc;
use crate::selection::Selection;
use crate::util::trim;
use rsm_dom::NodeId;
use rsm_editing::point::Point;

impl Doc {
    /// El elemento detras (o delante) de `from` en el orden de tabulacion; sin `from`, el primero
    /// (o el ultimo). No da la vuelta. `from` no tiene por que ser del orden.
    fn tab_next(&mut self, from: Option<NodeId>, forward: bool) -> Option<NodeId> {
        self.flush();
        let doc = self.dom.doc();
        let inert = |n: NodeId| doc.attr(n, "inert").is_some();
        let index = |n: NodeId| doc.attr(n, "tabindex").and_then(|t| trim(t).parse::<i32>().ok()).unwrap_or(0);
        // Primero los de `tabindex` positivo, de menor a mayor; los demas, despues.
        let place = |n: NodeId, i: usize| (Some(index(n)).filter(|t| *t > 0).unwrap_or(i32::MAX), i);
        let mut order: Vec<(i32, usize, NodeId)> = Vec::new();
        let mut at = None;
        for (i, n) in doc.descendants(doc.root()).enumerate() {
            if Some(n) == from {
                at = Some(place(n, i));
            }
            if doc.element(n).is_none() || index(n) < 0 {
                continue;
            }
            let frame = self.view.env.tab_leaves && self.frames.node(key(n)) == Some(n);
            if !(frame || self.focusable(n) || self.bare_details(n)) || inert(n) || doc.ancestors(n).any(inert) {
                continue;
            }
            // De cada grupo de botones de opcion solo se visita el marcado.
            if self.kind(n) == Some(Kind::Radio) {
                let forms = self.view.shared.forms.borrow();
                let group = forms.group(doc, n);
                let on = group.iter().copied().find(|o| forms.checked(doc, *o));
                if on.or(group.first().copied()) != Some(n) && Some(n) != self.view.ui.focus {
                    continue;
                }
            }
            let visible = self.view.styles.style(n).is_some_and(|s| s.inherited.visibility == rsm_css::values::Visibility::Visible)
                && self.view.layout.bounding_client_rect(n).is_some();
            if visible {
                let (weight, i) = place(n, i);
                order.push((weight, i, n));
            }
        }
        order.sort_unstable();
        let next = match (at, forward) {
            (Some(at), true) => order.iter().find(|o| (o.0, o.1) > at),
            (Some(at), false) => order.iter().rev().find(|o| (o.0, o.1) < at),
            (None, true) => order.first(),
            (None, false) => order.last(),
        };
        next.map(|o| o.2)
    }

    /// Lleva el foco al elemento `n` como lo hace el tabulador, hacia delante o hacia atras.
    fn tab_focus(&mut self, n: NodeId, forward: bool) {
        self.focus(Some(n), true);
        // A un campo de fecha u hora se entra por su primera parte, o por la ultima hacia atras.
        if matches!(self.kind(n), Some(Kind::Moment(_))) {
            self.edit_moment(n, |m, _, parts| m.choose(if forward { 0 } else { parts.len() }, parts.len()));
        }
        if self.kind(n).is_some_and(|k| matches!(k, Kind::Text | Kind::Password))
            && let Some(c) = self.view.shared.forms.borrow_mut().get_mut(n)
        {
            c.edit.select_all();
        }
        // En un editable la ventana ya puso el cursor.
        if self.kind(n).is_some_and(Kind::is_text) {
            self.view.selection = Point::before(self.dom.doc(), n).map(Selection::caret);
        } else if self.editing_host_of(n) != Some(n) {
            self.view.selection = None;
        }
        self.reveal(n, Align::Nearest);
    }

    /// La tecla Tab: lleva el foco al elemento siguiente o anterior.
    pub(crate) fn tab(&mut self, forward: bool) {
        let next = self.tab_next(self.view.ui.focus, forward);
        if !self.view.env.tab_leaves {
            if let Some(n) = next.or_else(|| self.tab_next(None, forward)) {
                self.tab_focus(n, forward);
            }
            return;
        }
        self.input.tab_step = Some(match next {
            Some(n) if self.frames.node(key(n)) == Some(n) => TabStep::Child(key(n)),
            Some(n) => {
                self.tab_focus(n, forward);
                TabStep::Stayed
            }
            None => {
                self.focus(None, true);
                TabStep::Out
            }
        });
    }

    /// El recorrido llega de fuera: desde un extremo del documento, o desde el marco `after`.
    /// Sin `commit` solo se dice adonde iria.
    pub(crate) fn tab_enter(&mut self, after: Option<u32>, forward: bool, commit: bool) -> TabStep {
        let from = match after {
            // El marco ya no esta: se sigue fuera.
            Some(k) => match self.frames.node(k) {
                Some(n) => Some(n),
                None => return TabStep::Out,
            },
            None => None,
        };
        match self.tab_next(from, forward) {
            Some(n) if self.frames.node(key(n)) == Some(n) => TabStep::Child(key(n)),
            Some(n) => {
                if commit {
                    self.tab_focus(n, forward);
                    self.push_selection();
                    self.push_field_selection();
                }
                TabStep::Stayed
            }
            None => TabStep::Out,
        }
    }
}
