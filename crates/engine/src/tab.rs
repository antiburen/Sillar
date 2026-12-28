//! El recorrido con el tabulador. Sin anfitrion que lo recoja, al llegar al final da la vuelta;
//! con el ([`crate::Page::tab_leaves`]), dice adonde sigue y entra en los marcos, que estan en el
//! orden del arbol como los campos. A que documento va el foco lo decide el anfitrion.
//!
//! Sigue el arbol aplanado. Cada raiz de sombra y cada ranura es un recorrido aparte, con su propio
//! orden de `tabindex`, que va entero donde esta su anfitrion (o ella) en el de fuera. Con
//! `tabindex` negativo se salta, salvo que se salga de dentro; y desde un elemento o un recorrido
//! con `tabindex` negativo se sigue por el orden del arbol.

use crate::forms::Kind;
use crate::frames::key;
use crate::host::TabStep;
use crate::input::Align;
use crate::page::Doc;
use crate::selection::Selection;
use crate::util::trim;
use sillar_dom::{Document, NodeId};
use sillar_editing::point::Point;
use std::collections::HashMap;

/// Sitio en el orden de tabulacion: el que ocupa en cada recorrido que lo contiene, de fuera
/// adentro. Dentro de uno, primero los de `tabindex` positivo, de menor a mayor, y despues los
/// demas; a igualdad, el orden del arbol.
type Place = Vec<(i32, usize)>;

/// Sombras anidadas que se siguen: mas adentro va en el recorrido de fuera y ya no se delega.
const MAX_NESTED: usize = 64;

/// `n` es `top` o cuelga de el en el arbol aplanado.
fn under(doc: &Document, n: NodeId, top: NodeId) -> bool {
    std::iter::successors(Some(n), |&n| doc.flat_parent(n)).any(|a| a == top)
}

/// Anfitrion de una raiz de sombra, o ranura: lo suyo se recorre aparte.
fn owns_scope(doc: &Document, n: NodeId) -> bool {
    doc.shadow_root(n).is_some() || doc.element(n).is_some_and(|e| e.is_html("slot"))
}

/// El sitio que sigue a `at`. `negative` son los niveles de `at` que tienen `tabindex` negativo, de
/// fuera adentro: desde ellos no hay sitio en el orden y se sigue por el del arbol.
fn step(order: &[(Place, NodeId)], at: &Place, negative: &[usize], forward: bool) -> Option<NodeId> {
    let past = |o: &Place, at: &Place| if forward { o > at } else { o < at };
    let nearest = |found: Vec<&(Place, NodeId)>, level: usize| {
        let key = |o: &&(Place, NodeId)| (if forward { o.0[level].1 } else { usize::MAX - o.0[level].1 }, o.0.clone());
        let best = found.iter().map(|o| key(o).0).min()?;
        let within = found.into_iter().filter(|o| key(o).0 == best);
        if forward { within.min_by(|a, b| a.0.cmp(&b.0)) } else { within.max_by(|a, b| a.0.cmp(&b.0)) }.map(|o| o.1)
    };
    let mut at = at.clone();
    if let Some(&inner) = negative.last() {
        // Primero lo que quede dentro, en su orden.
        let mut inside = order.iter().filter(|o| o.0.starts_with(&at[..=inner]) && past(&o.0, &at));
        if let Some(o) = if forward { inside.next() } else { inside.next_back() } {
            return Some(o.1);
        }
        for &level in negative.iter().rev() {
            let found: Vec<_> = order
                .iter()
                .filter(|o| o.0.len() > level && o.0[..level] == at[..level] && if forward { o.0[level].1 > at[level].1 } else { o.0[level].1 < at[level].1 })
                .collect();
            if let Some(n) = nearest(found, level) {
                return Some(n);
            }
        }
        // Agotado el recorrido, se sigue desde quien lo tiene.
        at.truncate(negative[0]);
        if at.is_empty() {
            return None;
        }
        let mut rest = order.iter().filter(|o| !(o.0.len() > at.len() && o.0.starts_with(&at)) && (past(&o.0, &at) || (!forward && o.0 == at)));
        return if forward { rest.next() } else { rest.next_back() }.map(|o| o.1);
    }
    let mut rest = order.iter().filter(|o| past(&o.0, &at));
    if forward { rest.next() } else { rest.next_back() }.map(|o| o.1)
}

impl Doc {
    /// El elemento detras (o delante) de `from` en el orden de tabulacion; sin `from`, el primero
    /// (o el ultimo). No da la vuelta. `from` no tiene por que ser del orden.
    fn tab_next(&mut self, from: Option<NodeId>, forward: bool) -> Option<NodeId> {
        self.flush();
        let doc = self.dom.doc();
        let mut order: Vec<(Place, NodeId)> = Vec::new();
        let mut at = None;
        // El sitio de cada recorrido abierto (el 0, el del documento) y sus niveles negativos, y
        // lo pendiente con el recorrido de cada uno y, con `reading-flow`, su puesto.
        let mut scopes: Vec<(Place, Vec<usize>)> = vec![(Vec::new(), Vec::new())];
        // Con un dialogo modal abierto, lo de fuera no se visita.
        let mut pending: Vec<(NodeId, usize, Option<i32>)> = match self.view.modal_dialog(self.dom.doc()) {
            Some(m) => vec![(m, 0, None)],
            None => doc.flat_children(doc.root()).map(|c| (c, 0, None)).collect(),
        };
        let mut ranks = HashMap::new();
        pending.reverse();
        let mut i = 0;
        while let Some((n, scope, rank)) = pending.pop() {
            i += 1;
            let element = doc.element(n).is_some();
            let index = doc.attr(n, "tabindex").and_then(|t| trim(t).parse::<i32>().ok()).unwrap_or(0);
            let (mut place, mut negative) = scopes[scope].clone();
            // Lo de un orden de lectura va en ese orden, sin mirar su `tabindex`.
            place.push((rank.unwrap_or(if index > 0 { index } else { i32::MAX }), i));
            if index < 0 && rank.is_none() {
                negative.push(place.len() - 1);
            }
            if Some(n) == from {
                at = Some((place.clone(), negative.clone()));
            }
            let owner = element && owns_scope(doc, n);
            // Se salta entero lo inerte, y lo de un anfitrion o una ranura con `tabindex` negativo
            // del que no se salga.
            let inside = || from.is_some_and(|f| f != n && under(doc, f, n));
            if element && (doc.attr(n, "inert").is_some() || (owner && index < 0 && !inside())) {
                if from.is_some_and(|f| under(doc, f, n)) {
                    at = Some((place, negative));
                }
                continue;
            }
            if element && index >= 0 && self.tab_stop(n) {
                order.push((place.clone(), n));
            }
            // Lo de un `display: contents` de un orden de lectura va junto, donde caiga el primero
            // de sus hijos; entre si, en el mismo orden. Lo de una ranura se reparte entre lo demas.
            let contents = rank.is_some() && element && self.is_contents(n);
            let deep = place.len() > MAX_NESTED;
            let flow = if element && !contents && !deep { self.reading_ranks(n) } else { None };
            let ordered = contents || flow.is_some();
            ranks.extend(flow.into_iter().flatten());
            let slot = contents && doc.element(n).is_some_and(|e| e.is_html("slot"));
            let inner = if !slot && !deep && (owner || ordered || rank.is_some()) {
                scopes.push((place, negative));
                scopes.len() - 1
            } else {
                scope
            };
            let first = pending.len();
            let mut last = 0;
            pending.extend(doc.flat_children(n).map(|c| {
                let rank = ordered.then(|| {
                    last = ranks.get(&c).copied().unwrap_or(last);
                    last
                });
                (c, inner, rank)
            }));
            pending[first..].reverse();
        }
        order.sort_unstable();
        match at {
            Some((at, negative)) => step(&order, &at, &negative, forward),
            None => if forward { order.first() } else { order.last() }.map(|o| o.1),
        }
    }

    /// El tabulador se para en el elemento `n`.
    fn tab_stop(&self, n: NodeId) -> bool {
        let doc = self.dom.doc();
        // Dentro de un marco en blanco todo marco es una parada.
        let frame = if self.in_blank_frame() {
            doc.element(n).is_some_and(|e| e.is_html("iframe"))
        } else {
            self.view.env.tab_leaves && self.frames.node(key(n)) == Some(n)
        };
        // El anfitrion que delega el foco no se visita: si lo de dentro.
        let delegates = doc.shadow_root(n).and_then(|r| doc.shadow_info(r)).is_some_and(|i| i.delegates_focus);
        if delegates || !(frame || self.focusable(n) || self.bare_details(n)) {
            return false;
        }
        // De cada grupo de botones de opcion solo se visita el marcado.
        if self.kind(n) == Some(Kind::Radio) {
            let forms = self.view.shared.forms.borrow();
            let group = forms.group(doc, n);
            let on = group.iter().copied().find(|o| forms.checked(doc, *o));
            if on.or(group.first().copied()) != Some(n) && Some(n) != self.view.ui.focus {
                return false;
            }
        }
        self.view.styles.style(n).is_some_and(|s| s.inherited.visibility == sillar_css::values::Visibility::Visible)
            && self.view.layout.bounding_client_rect(n).is_some()
    }

    /// Lo que enfoca pulsar en `n`: el mismo si lo admite; de un anfitrion con `delegatesFocus`, lo
    /// primero de su sombra, salvo que el foco ya este dentro. `depth`: anfitriones ya bajados.
    pub(crate) fn click_focus(&self, n: NodeId, depth: usize) -> Option<NodeId> {
        let doc = self.dom.doc();
        let root = doc.shadow_root(n).filter(|&r| depth < MAX_NESTED && doc.shadow_info(r).is_some_and(|i| i.delegates_focus));
        let Some(root) = root else { return Some(n).filter(|&n| self.focusable(n)) };
        let inside = self.view.ui.focus.filter(|&f| doc.shadow_hosts_of(f).any(|h| h == n));
        inside.or_else(|| {
            let (first, rest): (Vec<NodeId>, Vec<NodeId>) = doc.descendants(root).partition(|&c| doc.attr(c, "autofocus").is_some());
            first.into_iter().chain(rest).find_map(|c| self.click_focus(c, depth + 1))
        })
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

    /// Lleva el foco a `n`, adonde llego el tabulador. En un marco en blanco se entra: a lo
    /// primero (o lo ultimo) de su documento, o a su ventana si no tiene nada.
    fn tab_into(&mut self, n: NodeId, forward: bool) {
        let Some(step) = self.blank_frame(n) else { return self.tab_focus(n, forward) };
        self.reveal(n, Align::Nearest);
        self.focus(Some(n), false);
        // Un oyente de entonces puede haberse llevado el foco.
        if self.view.ui.focus != Some(n) {
            return;
        }
        self.in_frame(step, |d| {
            if let Some(m) = d.tab_next(None, forward) {
                d.tab_into(m, forward);
            }
        });
    }

    /// La tecla Tab: lleva el foco al elemento siguiente o anterior.
    pub(crate) fn tab(&mut self, forward: bool) {
        // Sin nada enfocado se sigue desde donde se pulso, o desde el fragmento de la direccion.
        self.tab_from(self.view.ui.focus.or(self.view.ui.tab_start), forward);
    }

    /// Sigue el recorrido desde `from`. Si en un marco en blanco no queda nada, lo apunta y sigue
    /// quien lo contiene.
    pub(crate) fn tab_from(&mut self, from: Option<NodeId>, forward: bool) {
        let next = self.tab_next(from, forward);
        if self.in_blank_frame() {
            match next {
                Some(n) => self.tab_into(n, forward),
                None => self.input.tab_out = Some(forward),
            }
            return;
        }
        if !self.view.env.tab_leaves {
            if let Some(n) = next.or_else(|| self.tab_next(None, forward)) {
                self.tab_into(n, forward);
            }
            return;
        }
        self.input.tab_step = Some(match next {
            Some(n) if self.frames.node(key(n)) == Some(n) && self.blank_frame(n).is_none() => TabStep::Child(key(n)),
            Some(n) => {
                self.tab_into(n, forward);
                TabStep::Stayed
            }
            None => {
                self.focus(None, true);
                // Al volver a la pagina se empieza por un extremo.
                self.view.ui.tab_start = None;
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
            Some(n) if self.frames.node(key(n)) == Some(n) && self.blank_frame(n).is_none() => TabStep::Child(key(n)),
            Some(n) => {
                if commit {
                    self.tab_into(n, forward);
                    self.push_selection();
                    self.push_field_selection();
                }
                TabStep::Stayed
            }
            None => TabStep::Out,
        }
    }
}
