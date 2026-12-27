//! Estado de los elementos para las pseudoclases (`:focus`, `:checked`...).

use crate::cx::Cx;
use crate::forms::ValiditySeen;
use sillar_css::{ElementState, StateFlags};
use sillar_dom::NodeId;
use std::cell::RefCell;

/// Vista del estado dinamico: lo que conoce este crate (foco, formularios,
/// dialogos) mas lo que conoce el integrador (`hover`, `active`...).
pub(crate) struct StateView<'a> {
    cx: &'a Cx,
    /// Si el selector mira la validez, lo ya averiguado de ella. Calcularla cuesta: sin eso no se
    /// calcula.
    validity: Option<RefCell<ValiditySeen>>,
}
impl<'a> StateView<'a> {
    pub fn new(cx: &'a Cx, asks_validity: bool) -> Self {
        StateView { cx, validity: asks_validity.then(Default::default) }
    }
}
impl ElementState for StateView<'_> {
    fn state(&self, node: NodeId) -> StateFlags {
        let f = element_state(self.cx, node);
        if let Some(seen) = &self.validity
            && let (Ok(d), Ok(s)) = (self.cx.doc.try_borrow(), self.cx.s.try_borrow())
            && (crate::areas::areas().forms.invalid)(self.cx, d.get(), &s, node, &mut seen.borrow_mut())
        {
            return f | StateFlags::INVALID;
        }
        f
    }
}

#[doc(hidden)] // interno de sillar-webapi
pub fn element_state(cx: &Cx, node: NodeId) -> StateFlags {
    let mut f = match cx.host.try_borrow() {
        Ok(h) => h.interaction_state(node).0,
        Err(_) => 0,
    };
    // El foco lo decide este crate; el integrador solo sabe si se llego a el con el teclado.
    let keyboard = f & StateFlags::FOCUS_VISIBLE.0 != 0;
    f &= !(StateFlags::FOCUS.0 | StateFlags::FOCUS_WITHIN.0 | StateFlags::FOCUS_VISIBLE.0);
    let focused = cx.page.try_borrow().ok().and_then(|p| p.focused);
    if let Some(fo) = focused {
        if fo == node {
            f |= StateFlags::FOCUS.0 | StateFlags::FOCUS_WITHIN.0;
            if keyboard || cx.page.try_borrow().is_ok_and(|p| p.focus_visible) {
                f |= StateFlags::FOCUS_VISIBLE.0;
            }
        } else if let Ok(d) = cx.doc.try_borrow() {
            // El anfitrion de la sombra donde esta el foco tambien es `:focus`.
            if d.get().shadow_hosts_of(fo).any(|a| a == node) {
                f |= StateFlags::FOCUS.0;
            }
            if d.get().flat_chain(fo).any(|a| a == node) {
                f |= StateFlags::FOCUS_WITHIN.0;
            }
        }
    }
    if cx.page.try_borrow().is_ok_and(|p| p.media.pip.as_ref().is_some_and(|s| s.node == node)) {
        f |= StateFlags::PICTURE_IN_PICTURE.0;
    }
    // Un elemento a pantalla completa tambien es `:modal`.
    if cx.page.try_borrow().is_ok_and(|p| p.fullscreen.contains(node)) {
        f |= StateFlags::FULLSCREEN.0 | StateFlags::MODAL.0;
    }
    if let (Ok(d), Ok(s)) = (cx.doc.try_borrow(), cx.s.try_borrow()) {
        f |= (crate::areas::areas().forms.state_flags)(cx, d.get(), &s, node);
        if !d.get().is_defined(node) {
            f |= StateFlags::UNDEFINED.0;
        }
    }
    StateFlags(f)
}
