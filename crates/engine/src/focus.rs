//! El foco entre marcos. Donde esta lo decide el anfitrion (el navegador); aqui, lo que ve cada
//! documento cuando se mueve y lo que un script suyo pide.

use crate::frames::key;
use crate::host::{FrameFocus, Host};
use crate::page::Doc;
use sillar_css::values::{Display, Visibility};
use sillar_dom::NodeId;
use sillar_webapi as w;

/// Candidatos a `autofocus` que se guardan hasta el paso de renderizado.
const MAX_AUTOFOCUS: usize = 64;

impl Doc {
    /// HTML «register an autofocus candidate». Lo de dentro de un diálogo o popover cerrado, o de
    /// algo oculto, no se apunta: al abrirlo manda su propio enfoque, que en la norma da además el
    /// `autofocus` de la carga por atendido.
    pub(crate) fn autofocus_candidate(&mut self, n: NodeId) {
        let doc = self.dom.doc();
        let shut =
            |a| doc.element(a).is_some_and(|x| x.is_html("dialog") && x.attr("open").is_none() || x.attr("popover").is_some() || x.attr("hidden").is_some());
        if doc.ancestors(n).any(shut) {
            return;
        }
        if let Some(list) = self.autofocus.as_mut().filter(|_| !self.view.env.autofocus_denied) {
            list.retain(|&x| x != n);
            if list.len() < MAX_AUTOFOCUS {
                list.push(n);
            }
        }
    }

    pub(crate) fn autofocus_waits(&self) -> bool {
        self.autofocus.as_ref().is_some_and(|l| !l.is_empty())
    }

    /// HTML «flush autofocus candidates», un paso de "actualizar el renderizado": el primero que
    /// admite el foco lo toma, con sus eventos, si nada lo tiene ni la URL apunta a un elemento.
    pub(crate) fn flush_autofocus(&mut self, host: &mut dyn Host) {
        // Con una hoja que bloquea scripts por llegar, lo que se puede enfocar aún no se sabe.
        if !self.autofocus_waits() || self.scripts_held() {
            return;
        }
        let list = self.autofocus.as_mut().map(std::mem::take).unwrap_or_default();
        if self.view.ui.focus.is_some() || self.view.ui.target.is_some() {
            self.autofocus = None;
            return;
        }
        let at = self.now();
        self.view.flush(self.dom.doc(), at);
        let Some(n) = list.into_iter().find(|&n| self.dom.doc().is_connected(n) && self.keeps_focus(n)) else { return };
        self.autofocus = None;
        self.focus(Some(n), true);
        self.drain(host);
    }

    /// El foco de la pestana estaba en `old` y pasa a `at`, visto desde este documento. Quien lo
    /// pierde avisa a su elemento y despues a su ventana; el `<iframe>` que lo tiene pasa a ser su
    /// elemento activo, sin avisos.
    pub(crate) fn frame_focus(&mut self, old: FrameFocus, at: FrameFocus) {
        let element = |d: &Doc, at| match at {
            FrameFocus::Child(k) => d.frames.node(k),
            _ => None,
        };
        let (was, now) = (element(self, old), element(self, at));
        let in_front = !self.view.env.window_behind;
        if old == FrameFocus::Here {
            self.close_popup(true);
            self.view.set_active(self.dom.doc(), None);
            if self.view.ui.focus.is_some() && self.view.ui.focus != now {
                self.focus(None, false);
            }
            if in_front {
                self.js(|w| w.window_focus_event(false));
            }
        }
        self.view.env.frame_focus = at;
        self.view.ui.window_focus = self.view.env.has_focus();
        if now.is_some() {
            self.focus_silently(now);
        } else if was.is_some() && self.view.ui.focus == was {
            self.focus_silently(None);
        }
        if at == FrameFocus::Here {
            // El campo enfocado se vuelve a anunciar: lo dicho sin tener el foco no se atendio.
            self.input.text_input = None;
            if in_front {
                self.js(|w| w.window_focus_event(true));
            }
        }
        self.show_caret();
    }

    /// La ventana del sistema deja de estar delante, o vuelve: el documento con el foco avisa a su
    /// elemento activo y a su ventana.
    pub(crate) fn window_switched(&mut self, on: bool) {
        let changed = self.view.env.window_behind == on;
        self.view.env.window_behind = !on;
        self.view.ui.window_focus = self.view.env.has_focus();
        if changed && self.view.env.frame_focus == FrameFocus::Here {
            self.js(move |w| w.window_switched(on));
        }
    }

    /// El "focus fixup" de HTML: quien tenia el foco y ya no puede tenerlo (desactivado, inerte,
    /// sin caja, sin lo que lo hacia enfocable) lo pierde en el siguiente pintado, avisando.
    pub(crate) fn focus_fixup(&mut self, host: &mut dyn Host) {
        let Some(n) = self.view.ui.focus.filter(|&n| !self.keeps_focus(n)) else { return };
        self.focus(None, false);
        // El tabulador sigue desde donde estaba.
        self.view.ui.tab_start = Some(n);
        self.drain(host);
    }

    /// Ante la duda, si: quitar el foco de mas dejaria al usuario escribiendo en ningun sitio.
    fn keeps_focus(&self, n: NodeId) -> bool {
        let doc = self.dom.doc();
        // El que tiene el foco de un marco lo decide el anfitrion.
        let Some(e) = doc.element(n).filter(|_| doc.is_connected(n) && self.frames.node(key(n)) != Some(n)) else { return true };
        if ["html", "body"].iter().any(|t| e.is_html(t)) {
            return true;
        }
        // Lo de reserva de un `<canvas>` y las areas de un mapa admiten el foco sin tener caja.
        let boxless = e.is_html("area") || doc.ancestors(n).any(|a| doc.element(a).is_some_and(|e| e.is_html("canvas")));
        let style = |a| self.view.styles.style(a);
        let hidden = !boxless
            && (style(n).is_some_and(|s| s.inherited.visibility != Visibility::Visible)
                || doc.flat_chain(n).any(|a| style(a).is_some_and(|s| s.layout.display == Display::None)));
        let by_nature = ["dialog", "iframe", "object", "embed", "frame"].iter().any(|t| e.is_html(t));
        !hidden && !doc.is_inert(n, self.view.modal_dialog(doc)) && (by_nature || self.focusable(n) || self.bare_details(n))
    }

    fn focus_silently(&mut self, n: Option<NodeId>) {
        self.view.set_focus(self.dom.doc(), n, false);
        self.js(move |w| w.set_focus_silently(n));
    }

    /// Un script llamo a `focus()` en el elemento `n`, o en su ventana (`None`): si con eso el
    /// teclado cambiaria de documento, se le pide al anfitrion.
    pub(crate) fn focus_wanted(&mut self, host: &mut dyn Host, n: Option<NodeId>) {
        let at = self.view.env.frame_focus;
        // Un marco en blanco lo atiende este documento: el teclado no va a otro.
        match n.filter(|&n| self.frames.node(key(n)) == Some(n) && self.blank_frame(n).is_none()).map(key) {
            Some(k) if at != FrameFocus::Child(k) => host.window_op(w::WindowOp::Focus(w::WindowRef::Child(k)), None),
            None if at != FrameFocus::Here => host.window_op(w::WindowOp::FocusSelf, None),
            _ => {}
        }
    }
}
