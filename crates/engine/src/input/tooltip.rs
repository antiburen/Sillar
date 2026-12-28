//! La informacion orientativa de lo que hay bajo el raton (HTML, «The title attribute» y «advisory
//! information»): el `title` del elemento o de su antepasado HTML mas cercano en el arbol aplanado
//! (como Chrome, cruza las sombras), y el `<title>` hijo de un elemento SVG. Aqui solo se dice el
//! texto; cuando y donde se ensena lo decide el navegador.

use crate::host::Host;
use crate::page::Doc;
use sillar_dom::NodeId;
use sillar_dom::advisory::{advisory, normalized};

/// De que elemento sale un texto (y en que marco en blanco esta, si en alguno) y cual es.
pub(crate) type Tip = Option<(Option<NodeId>, NodeId, String)>;

/// Lo que se calculo la ultima vez en un documento, para no volver a recorrerlo mientras el raton
/// siga sobre el mismo nodo y nada haya cambiado.
#[derive(Default)]
pub(crate) struct Seen {
    /// El nodo bajo el raton, la version del DOM y la de los formularios.
    key: Option<(NodeId, u64, u64)>,
    tip: Tip,
}

impl Doc {
    /// Sin ningun `title`, lo que un control ensena de suyo (lo sabe su ventana).
    fn control_tip(&mut self, n: NodeId) -> Option<String> {
        let input = self.dom.doc().element(n).filter(|e| e.is_html("input"))?;
        let file = input.attr("type").is_some_and(|t| t.eq_ignore_ascii_case("file"));
        let text = self.js(|w| w.default_tooltip(n))?;
        let text = if text.is_empty() && file { sillar_strings::FILE_NONE.to_string() } else { text };
        Some(normalized(std::iter::once(text.as_str())))
    }

    /// Dice al anfitrion lo que hay que ensenar, si no es lo ultimo que se le dijo.
    pub(crate) fn tell_tip(&mut self, host: &mut dyn Host, tip: Tip) {
        if self.input.tip != tip {
            host.set_hover_title(tip.as_ref().map(|t| t.2.as_str()));
            self.input.tip = tip;
        }
    }

    /// El raton esta sobre `n` (`None`: sobre nada que pueda decir algo).
    pub(crate) fn hover_tip(&mut self, host: &mut dyn Host, n: Option<NodeId>) {
        let Some(n) = n else {
            self.input.seen = Seen::default();
            return self.tell_tip(host, None);
        };
        let key = (n, self.dom.doc().version(), self.view.shared.forms.borrow().revision());
        if self.input.seen.key != Some(key) {
            let frame = self.frame_in();
            let found = match advisory(self.dom.doc(), n) {
                Some((source, text)) => Some((source, text)),
                // Sin ningun `title`, lo que un control ensena de suyo (lo sabe su ventana).
                None => self.control_tip(n).map(|t| (n, t)),
            };
            let tip = found.filter(|t| !t.1.is_empty()).map(|(source, text)| (frame, source, text));
            self.input.seen = Seen { key: Some(key), tip };
        }
        let tip = self.input.seen.tip.clone();
        self.tell_tip(host, tip);
    }

    /// Un script (o lo que se escribe en un control) cambio algo con la informacion a la vista: se
    /// vuelve a mirar que hay bajo el raton. Sin nada dicho no cuesta nada.
    pub(crate) fn refresh_tip(&mut self, host: &mut dyn Host) {
        if let Some(step) = self.input.inside {
            self.in_frame(step, |d| d.refresh_tip(host));
            return;
        }
        let Some((_, version, forms)) = self.input.seen.key.filter(|_| self.input.tip.is_some()) else { return };
        if (version, forms) == (self.dom.doc().version(), self.view.shared.forms.borrow().revision()) {
            return;
        }
        let Some((x, y)) = self.input.mouse else { return };
        self.flush();
        // Lo que habia debajo pudo irse, esconderse o moverse.
        let hit = self.view.hit_test(self.dom.doc(), x, y).filter(|h| !h.scrollbar).map(|h| h.element);
        self.hover_tip(host, hit);
    }

    /// El documento deja de verse: el navegador ya no guarda lo que se le dijo.
    pub(crate) fn forget_tip(&mut self) {
        (self.input.tip, self.input.seen) = (None, Seen::default());
    }
}
