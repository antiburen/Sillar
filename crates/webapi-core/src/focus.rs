//! Foco: `focus()`, `blur()`, `activeElement` y eventos de foco.

use crate::bind::*;
use crate::cx::{Cx, Res, UNDEF};
use crate::events::{self, Tgt};
use crate::forms;
use sillar_dom::{Namespace, NodeId};
use sillar_js::{CallInfo, HostResult, Runtime};

/// `document.activeElement`: el elemento con foco o el cuerpo.
pub(crate) fn active_element(cx: &Cx, doc: NodeId) -> Option<NodeId> {
    let d = cx.doc();
    if doc != d.root() {
        return None;
    }
    if let Some(f) = cx.page.borrow().focused.filter(|&f| d.is_connected(f)) {
        return Some(f);
    }
    crate::document::body_of(&d, doc).or_else(|| d.document_element())
}

fn focusable(cx: &Cx, n: NodeId) -> bool {
    let d = cx.doc();
    let Some(e) = d.element(n) else { return false };
    // Lo inerte se hereda por el arbol aplanado; lo que no se pinta, por sus anfitriones.
    if !d.is_connected(n) || d.is_inert(n, cx.s.borrow().modal_dialog(&d)) {
        return false;
    }
    // Lo deshabilitado, por su atributo o por su `fieldset`.
    let control = e.namespace == Namespace::Html && matches!(&*e.name.as_str(), "button" | "input" | "select" | "textarea");
    if (control || d.is_form_associated(n)) && forms::is_disabled(&d, n) {
        return false;
    }
    let media = (e.is_html("audio") || e.is_html("video")) && crate::domcore::has_attr(&d, n, "controls");
    media
        || crate::domcore::has_attr(&d, n, "tabindex")
        || crate::elements::default_focusable(&d, n)
        || e.is_html("dialog")
        || crate::elements::is_editing_host(&d, n)
}

/// Mueve el foco con sus eventos (`blur`, `focusout`, `focus`, `focusin`), todos del navegador,
/// tambien los que provoca un guion.
#[doc(hidden)] // interno de sillar-webapi
pub fn set_focus(cx: &Cx, rt: &mut Runtime, new: Option<NodeId>) -> Res<()> {
    // Con marcos en blanco el teclado pasa antes de un documento a otro.
    if (crate::areas::areas().focus_moves)(cx, rt, new)? {
        return Ok(());
    }
    let old = cx.page.borrow().focused;
    if old == new {
        return Ok(());
    }
    // Mientras avisa lo que lo pierde no lo tiene nadie: `activeElement` es el cuerpo.
    cx.page.borrow_mut().focused = None;
    cx.with_host(|h, d| h.focus_changed(d, new));
    if let Some(o) = old.filter(|&o| cx.doc().is_connected(o)) {
        // Como Chrome, el `change` de lo escrito va delante.
        (crate::areas::areas().forms.commit_value)(cx, rt, o)?;
        fire_focus(cx, rt, o, "blur", false, new)?;
        fire_focus(cx, rt, o, "focusout", true, new)?;
    }
    // Un oyente enfoco otra cosa: manda lo suyo.
    let Some(n) = new.filter(|_| cx.page.borrow().focused.is_none()) else { return Ok(()) };
    // Ni lo que un oyente quito o deshabilito.
    if old.is_some() && (!cx.doc().is_connected(n) || forms::is_disabled(&cx.doc(), n)) {
        cx.with_host(|h, d| h.focus_changed(d, None));
        return Ok(());
    }
    cx.page.borrow_mut().focused = Some(n);
    fire_focus(cx, rt, n, "focus", false, old)?;
    fire_focus(cx, rt, n, "focusin", true, old)?;
    // Al enfocar un editable el cursor va a su principio, si no estaba ya dentro.
    // En un `canvas` (con `editContext`) no hay donde ponerlo.
    if cx.page.borrow().focused == Some(n) && crate::elements::is_editing_host(&cx.doc(), n) && !cx.doc().element(n).is_some_and(|e| e.is_html("canvas")) {
        crate::range::caret_into(cx, rt, n)?;
    }
    Ok(())
}
/// Antes de quitar `node`: si lleva dentro el foco, este vuelve al documento sin `blur`,
/// `focusout` ni `change`, como dicen los «removing steps» de HTML (paso 2). Chrome si los dispara.
/// Lo que esos avisos habrian dejado cerrado se cierra igual: el `change` pendiente se olvida y la
/// vista suelta el foco con el nodo aun puesto, para que sus antepasados dejen de ser
/// `:focus-within`. Un marco con el foco se deja para despues de quitarlo: el teclado estaba en su
/// documento, que se va con el.
pub(crate) fn removing(cx: &Cx, node: NodeId) {
    let focused = cx.page.borrow().focused;
    let inside = focused.filter(|&f| {
        let d = cx.doc();
        if d.element(f).is_some_and(|e| e.is_html("iframe") || e.is_html("frame")) {
            return false;
        }
        let up = |&x: &NodeId| d.get(x).and_then(|y| y.parent()).or_else(|| d.shadow_host(x));
        d.is_connected(f) && std::iter::successors(Some(f), up).any(|x| x == node)
    });
    let Some(f) = inside else { return };
    cx.page.borrow_mut().focused = None;
    if let Some(x) = cx.s.borrow_mut().node_extra.get_mut(&f) {
        x.before_edit = None;
    }
    cx.with_host(|h, d| h.focus_changed(d, None));
}

fn fire_focus(cx: &Cx, rt: &mut Runtime, n: NodeId, ty: &str, bubbles: bool, related: Option<NodeId>) -> Res<()> {
    let w = cx.wrap(rt, n)?;
    let (ev, d) = events::new_trusted_event(cx, rt, "FocusEvent", ty, bubbles, false)?;
    events::with_event(cx, d, |e| e.composed = true);
    let r = cx.wrap_opt(rt, related)?;
    cx.slot_set(rt, ev, "relatedTarget", r)?;
    let g = rt.window_object();
    cx.slot_set(rt, ev, "view", g)?;
    events::dispatch(cx, rt, Tgt::Node(n), w, ev, d)?;
    Ok(())
}

/// `focus` o `blur` de la propia ventana: su documento gana o pierde el foco.
#[doc(hidden)] // interno de sillar-webapi
pub fn window_focus_event(cx: &Cx, rt: &mut Runtime, on: bool) -> Res<()> {
    let (ev, d) = events::new_trusted_event(cx, rt, "FocusEvent", if on { "focus" } else { "blur" }, false, false)?;
    events::with_event(cx, d, |e| e.composed = true);
    let g = rt.window_object();
    cx.slot_set(rt, ev, "view", g)?;
    events::dispatch(cx, rt, Tgt::Window, g, ev, d)?;
    Ok(())
}

/// La ventana del sistema se va o vuelve con este documento teniendo el foco: como en Chrome,
/// pierden el foco el elemento activo y despues la ventana, y lo recuperan al reves.
/// `activeElement` no cambia.
#[doc(hidden)] // interno de sillar-webapi
pub fn window_switched(cx: &Cx, rt: &mut Runtime, on: bool) -> Res<()> {
    if on {
        window_focus_event(cx, rt, true)?;
    }
    let focused = cx.page.borrow().focused.filter(|&n| cx.doc().is_connected(n));
    if let Some(n) = focused {
        let (own, bubbling) = if on { ("focus", "focusin") } else { ("blur", "focusout") };
        fire_focus(cx, rt, n, own, false, None)?;
        fire_focus(cx, rt, n, bubbling, true, None)?;
    }
    if !on {
        window_focus_event(cx, rt, false)?;
    }
    Ok(())
}

/// Quien recibe el foco que se pide para `n`: el mismo o, con `delegatesFocus`, de su sombra el que
/// lleve `autofocus` o lo admita. Si ya esta dentro, se queda. Se bajan 64 anfitriones como mucho.
fn focus_target(cx: &Cx, n: NodeId, depth: u8) -> Option<NodeId> {
    let root = {
        let d = cx.doc();
        d.shadow_root(n).filter(|&r| depth < 64 && d.shadow_info(r).is_some_and(|i| i.delegates_focus))
    };
    let Some(root) = root else { return focusable(cx, n).then_some(n) };
    let focused = cx.page.borrow().focused;
    let inside = {
        let d = cx.doc();
        focused.filter(|&f| d.is_connected(f) && d.shadow_hosts_of(f).any(|h| h == n))
    };
    if inside.is_some() {
        return inside;
    }
    let (first, rest): (Vec<NodeId>, Vec<NodeId>) = {
        let d = cx.doc();
        d.descendants(root).partition(|&c| crate::domcore::has_attr(&d, c, "autofocus"))
    };
    first.into_iter().chain(rest).find_map(|c| focus_target(cx, c, depth + 1))
}

/// Si `n` admite el foco ahora mismo: es enfocable y se pinta.
pub fn focusable_now(cx: &Cx, n: NodeId) -> bool {
    focusable(cx, n)
        && cx.with_host(|h, d| {
            !h.client_rects(d, n).is_empty() && h.computed_style(d, n, None).is_none_or(|s| s.inherited.visibility == sillar_css::values::Visibility::Visible)
        })
}

/// HTML «focus delegate» de un `<dialog>`: el primero de sus descendientes con `autofocus` que
/// admita el foco y, si no, el primero al que se llega con el tabulador.
pub fn dialog_delegate(cx: &Cx, dialog: NodeId) -> Option<NodeId> {
    let (marked, all): (Vec<NodeId>, Vec<NodeId>) = {
        let d = cx.doc();
        (d.descendants(dialog).filter(|&n| crate::domcore::has_attr(&d, n, "autofocus")).collect(), d.descendants(dialog).collect())
    };
    let usable = |n| focus_target(cx, n, 0).filter(|&t| focusable_now(cx, t));
    let tabbable = |n: &NodeId| {
        let d = cx.doc();
        let index = d.attr(*n, "tabindex").and_then(|v| v.trim().parse::<i32>().ok());
        index.map_or(!d.element(*n).is_some_and(|e| e.is_html("dialog")), |i| i >= 0)
    };
    marked.into_iter().find_map(usable).or_else(|| all.into_iter().filter(tabbable).find_map(usable))
}

/// Lleva el foco a `n`, o a quien delega, si algo lo admite. Devuelve quien.
pub fn focus_node(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<Option<NodeId>> {
    let Some(target) = focus_target(cx, n, 0) else { return Ok(None) };
    set_focus(cx, rt, Some(target))?;
    Ok(Some(target))
}

#[doc(hidden)] // interno de sillar-webapi
pub fn focus_method(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let n = crate::element::this_element(cx, rt, call)?;
    let prevent = dict_bool(cx, rt, call.arg(0), "preventScroll", false)?;
    let visible = dict_get(cx, rt, call.arg(0), "focusVisible")?;
    let target = focus_node(cx, rt, n)?;
    if let Some(n) = target
        && cx.page.borrow().focused == Some(n)
    {
        cx.host().focus_wanted(Some(n));
        cx.page.borrow_mut().focus_visible = rt.to_boolean(visible);
        if !prevent {
            cx.with_host(|h, d| h.scroll_into_view(d, n, "nearest", "nearest", crate::host::ScrollBehavior::Auto));
        }
    }
    let _ = forms::is_listed;
    UNDEF
}
#[doc(hidden)] // interno de sillar-webapi
pub fn blur_method(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let n = crate::element::this_element(cx, rt, call)?;
    let focused = cx.page.borrow().focused;
    // En un anfitrion que delega, tambien suelta lo que tiene el foco dentro de su sombra.
    let holds = focused.is_some_and(|f| {
        let d = cx.doc();
        let delegates = d.shadow_root(n).and_then(|r| d.shadow_info(r)).is_some_and(|i| i.delegates_focus);
        f == n || (delegates && d.shadow_hosts_of(f).any(|h| h == n))
    });
    if holds {
        set_focus(cx, rt, None)?;
    }
    UNDEF
}
