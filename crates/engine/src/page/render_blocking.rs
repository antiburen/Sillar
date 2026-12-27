//! Lo que retiene el primer pintado ademas de las hojas y del `<head>` (HTML, "render-blocking
//! mechanism"): los scripts con `blocking=render` que aun no se ejecutaron, que lleva la ventana, y
//! los `<link rel=expect>`, que valen tambien sin scripts. El plazo es el de las hojas.

use super::{Doc, DocKind};
use crate::util::trim;
use sillar_css::MediaList;
use sillar_dom::{Element, NodeId};

/// Enlaces `rel=expect` que se atienden a la vez.
const MAX_EXPECTS: usize = 64;

/// El elemento pide `blocking=render`.
pub(super) fn asks(e: &Element) -> bool {
    e.attr("blocking").is_some_and(|v| v.split_ascii_whitespace().any(|w| w.eq_ignore_ascii_case("render")))
}

impl Doc {
    /// Un `<link rel=expect>` entro o cambio. Solo cuenta antes de que el documento tenga `body`.
    pub(super) fn expect(&mut self, n: NodeId) {
        let list = self.expects.get_mut();
        if !self.body_seen && self.kind == DocKind::Html && list.len() < MAX_EXPECTS && !list.contains(&n) {
            list.push(n);
        }
    }

    /// Hay algo de esto por lo que no pintar aun. Los enlaces que ya cumplieron se olvidan.
    pub(super) fn render_blockers(&self) -> bool {
        let mut expects = self.expects.borrow_mut();
        expects.retain(|&n| self.expecting(n));
        !expects.is_empty() || self.dom.script().is_some_and(|s| s.window.render_blocked(self.dom.doc()))
    }

    /// El elemento que nombra el enlace aun no ha llegado entero, y el documento sigue cargando.
    fn expecting(&self, n: NodeId) -> bool {
        let doc = self.dom.doc();
        let Some(e) = doc.element(n).filter(|_| !self.parsed && !self.finished && doc.is_connected(n)) else { return false };
        let expect = e.attr("rel").is_some_and(|r| r.split_ascii_whitespace().any(|w| w.eq_ignore_ascii_case("expect")));
        let applies = e.attr("media").is_none_or(|m| MediaList::parse_str(m).matches(self.view.styles.device()));
        if !expect || !applies || !asks(e) {
            return false;
        }
        let Some(url) = e.attr("href").map(trim).filter(|h| !h.is_empty()).and_then(|h| self.base.join(h).ok()) else { return false };
        if url.without_fragment().as_str() != self.url.without_fragment().as_str() {
            return false;
        }
        // Sin elemento que nombrar (tambien el principio del documento) se espera al final.
        url.fragment().and_then(|f| crate::input::indicated(doc, f)).is_none_or(|t| self.dom.is_open(t))
    }
}
