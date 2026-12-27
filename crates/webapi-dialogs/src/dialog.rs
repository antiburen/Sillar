//! `<dialog>` (HTML): `show`, `showModal`, `close` y `requestClose`, `returnValue`, `closedBy` y
//! el cierre por clic fuera.

use crate::closewatch::{self, Watch};
use crate::popover;
use sillar_dom::NodeId;
use sillar_js::Runtime;
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res, UNDEF};
use sillar_webapi_core::domcore::{self, has_attr};
use sillar_webapi_core::element::this_element;
use sillar_webapi_core::events::Tgt;
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::focus;
use sillar_webapi_core::forms::state_changed;

/// Cierra un dialogo abierto, con `rv` en `returnValue`; `source` es el boton que lo pide.
pub(crate) fn close_dialog(cx: &Cx, rt: &mut Runtime, dl: NodeId, rv: Option<String>, source: Option<NodeId>) -> Res<()> {
    if !has_attr(&cx.doc(), dl, "open") {
        return Ok(());
    }
    popover::toggle_event(cx, rt, dl, "open", "closed", false, source)?;
    if !has_attr(&cx.doc(), dl, "open") {
        return Ok(());
    }
    popover::queue_toggle(cx, rt, dl, "open", "closed", source)?;
    domcore::remove_attribute(cx, rt, dl, None, "open")?;
    let modal;
    {
        let mut s = cx.s.borrow_mut();
        let x = s.node_extra.entry(dl).or_default();
        modal = std::mem::take(&mut x.dialog_modal);
        if let Some(v) = rv {
            x.return_value = Some(v);
        }
    }
    cx.s.borrow_mut().modals.retain(|&x| x != dl);
    closewatch::remove(cx, rt, Watch::Dialog(dl))?;
    state_changed(cx, rt, dl);
    give_focus_back(cx, rt, dl, modal)?;
    sillar_webapi_core::eventloop::queue_fire(cx, rt, Tgt::Node(dl), "close", false, false)?;
    Ok(())
}

/// HTML «close the dialog»: el foco vuelve a quien lo tenia al abrirlo, si seguia dentro o el
/// dialogo era modal. Sin mover el desplazamiento.
fn give_focus_back(cx: &Cx, rt: &mut Runtime, dl: NodeId, was_modal: bool) -> Res<()> {
    let Some(previous) = cx.s.borrow_mut().node_extra.entry(dl).or_default().previous_focus.take() else { return Ok(()) };
    let focused = cx.page.borrow().focused;
    let inside = focused.is_some_and(|f| {
        let d = cx.doc();
        f == dl || d.flat_chain(f).any(|a| a == dl)
    });
    if (inside || was_modal) && focus::focusable_now(cx, previous) {
        focus::focus_node(cx, rt, previous)?;
    }
    Ok(())
}

/// HTML «dialog focusing steps»: el propio dialogo si lleva `autofocus`; si no, a quien delegue, y
/// si no hay nadie, el dialogo.
fn focusing_steps(cx: &Cx, rt: &mut Runtime, dl: NodeId) -> Res<()> {
    let marked = has_attr(&cx.doc(), dl, "autofocus");
    let control = if marked { dl } else { focus::dialog_delegate(cx, dl).unwrap_or(dl) };
    if focus::focusable_now(cx, control) {
        focus::focus_node(cx, rt, control)?;
    }
    Ok(())
}

/// Pide cerrar un dialogo abierto: `cancel` y, si nadie lo impide, se cierra. Falso si se impidio.
pub(crate) fn dialog_request_close(cx: &Cx, rt: &mut Runtime, dl: NodeId, rv: Option<String>, by_user: bool, source: Option<NodeId>) -> Res<bool> {
    if !has_attr(&cx.doc(), dl, "open") || !cx.doc().is_connected(dl) {
        return Ok(true);
    }
    if !closewatch::cancel_dialog(cx, rt, dl, by_user)? {
        return Ok(false);
    }
    close_dialog(cx, rt, dl, rv, source)?;
    Ok(true)
}

/// HTML «dialog setup steps» y «cleanup steps»: con `open` puesto como sea, Escape y el clic fuera
/// cuentan segun `closedby`; sin el, ya no, y deja de ser modal para la vista.
pub(crate) fn open_changed(cx: &Cx, rt: &mut Runtime, dl: NodeId) -> Res<()> {
    let open = has_attr(&cx.doc(), dl, "open") && cx.doc().is_connected(dl);
    if open && closed_by(cx, dl) != "none" {
        closewatch::add(cx, rt, Watch::Dialog(dl))?;
    } else if !open {
        closewatch::remove(cx, rt, Watch::Dialog(dl))?;
    }
    state_changed(cx, rt, dl);
    Ok(())
}

/// `closedBy`: el del atributo o, sin uno conocido, `closerequest` si es modal y `none` si no.
pub(crate) fn closed_by(cx: &Cx, dl: NodeId) -> &'static str {
    let d = cx.doc();
    let v = d.attr(dl, "closedby").unwrap_or_default();
    match ["any", "closerequest", "none"].into_iter().find(|k| v.eq_ignore_ascii_case(k)) {
        Some(k) => k,
        None if cx.s.borrow().node_extra.get(&dl).is_some_and(|x| x.dialog_modal) && has_attr(&d, dl, "open") => "closerequest",
        None => "none",
    }
}

/// HTML «light dismiss open dialogs»: al soltar, si se pulso y se solto en el mismo dialogo (o
/// fuera de todos) y el de encima es otro con `closedby=any`, se pide cerrarlo.
pub(crate) fn dialog_light_dismiss(cx: &Cx, rt: &mut Runtime, up: bool, target: Option<NodeId>, at: Option<(f64, f64)>) -> Res<()> {
    let Some(top) = closewatch::top_dialog(cx, rt)? else { return Ok(()) };
    let clicked = clicked_dialog(cx, target, at);
    if !up {
        cx.s.borrow_mut().dialog_pointerdown = clicked;
        return Ok(());
    }
    let pressed = cx.s.borrow_mut().dialog_pointerdown.take();
    if pressed == clicked && clicked != Some(top) && closed_by(cx, top) == "any" {
        dialog_request_close(cx, rt, top, None, true, None)?;
    }
    Ok(())
}

/// HTML «nearest clicked dialog». El telon de un modal da el propio dialogo: fuera de su caja no
/// cuenta.
fn clicked_dialog(cx: &Cx, target: Option<NodeId>, at: Option<(f64, f64)>) -> Option<NodeId> {
    let target = target?;
    let is_modal = cx.s.borrow().node_extra.get(&target).is_some_and(|x| x.dialog_modal);
    if is_modal
        && has_attr(&cx.doc(), target, "open")
        && let Some((x, y)) = at
        && let Some(r) = cx.with_host(|h, d| h.client_rects(d, target)).first()
        && !(x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height)
    {
        return None;
    }
    let d = cx.doc();
    d.flat_chain(target).find(|&a| d.element(a).is_some_and(|e| e.is_html("dialog") && e.attr("open").is_some()))
}

/// `show()` y `showModal()` de un dialogo cerrado.
pub(crate) fn show_dialog(cx: &Cx, rt: &mut Runtime, n: NodeId, modal: bool, source: Option<NodeId>) -> Res<()> {
    if !popover::toggle_event(cx, rt, n, "closed", "open", true, source)? {
        return Ok(());
    }
    // Un oyente de `beforetoggle` pudo cambiarlo todo.
    if has_attr(&cx.doc(), n, "open") || modal && (!cx.doc().is_connected(n) || sillar_webapi_core::popover::is_open(cx, n)) {
        return Ok(());
    }
    popover::queue_toggle(cx, rt, n, "closed", "open", source)?;
    domcore::set_attribute(cx, rt, n, None, None, "open", "")?;
    let previous = cx.page.borrow().focused.filter(|&f| cx.doc().is_connected(f));
    cx.s.borrow_mut().node_extra.entry(n).or_default().previous_focus = previous;
    if modal {
        let d = cx.doc();
        let mut s = cx.s.borrow_mut();
        s.enter_layer(n);
        s.node_extra.entry(n).or_default().dialog_modal = true;
        // Los que se quitaron del documento o perdieron `open` sin `close()` salen aqui: la lista
        // no crece sin fin.
        s.modals.retain(|&x| x != n && d.is_connected(x) && d.attr(x, "open").is_some());
        s.modals.push(n);
    }
    // Uno que no es modal solo lo cierran Escape o un clic fuera si `closedby` lo dice.
    if modal || closed_by(cx, n) != "none" {
        closewatch::add(cx, rt, Watch::Dialog(n))?;
    }
    if modal {
        state_changed(cx, rt, n);
    }
    focusing_steps(cx, rt, n)?;
    Ok(())
}

/// Miembros de `HTMLDialogElement`; `HTMLDetailsElement` pasa por el mismo enganche y no anade nada.
pub(crate) fn members(name: &str, c: Cls) -> Cls {
    if name == "HTMLDetailsElement" {
        return c;
    }
    c.accessor(
        "closedBy",
        |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let v = closed_by(cx, n);
            sv(rt, v)
        },
        |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let v = arg_str(cx, rt, call, 0)?;
            domcore::set_attribute(cx, rt, n, None, None, "closedby", &v)?;
            UNDEF
        },
    )
    .accessor(
        "returnValue",
        |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let v = cx.s.borrow().node_extra.get(&n).and_then(|x| x.return_value.clone()).unwrap_or_default();
            sv(rt, &v)
        },
        |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let v = arg_str(cx, rt, call, 0)?;
            cx.s.borrow_mut().node_extra.entry(n).or_default().return_value = Some(v.into());
            UNDEF
        },
    )
    .method("show", 0, |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        if has_attr(&cx.doc(), n, "open") {
            if cx.s.borrow().node_extra.get(&n).is_some_and(|x| x.dialog_modal) {
                return Err(dom_err(cx, rt, "InvalidStateError", "The dialog is already open as a modal dialog."));
            }
            return UNDEF;
        }
        show_dialog(cx, rt, n, false, None)?;
        UNDEF
    })
    .method("showModal", 0, |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        if has_attr(&cx.doc(), n, "open") {
            if cx.s.borrow().node_extra.get(&n).is_some_and(|x| x.dialog_modal) {
                return UNDEF;
            }
            return Err(dom_err(cx, rt, "InvalidStateError", "The dialog is already open as a non-modal dialog."));
        }
        if !cx.doc().is_connected(n) {
            return Err(dom_err(cx, rt, "InvalidStateError", "The element is not in a Document."));
        }
        show_dialog(cx, rt, n, true, None)?;
        UNDEF
    })
    .method("close", 0, |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        let rv = opt_str(cx, rt, call.arg(0))?;
        close_dialog(cx, rt, n, rv, None)?;
        UNDEF
    })
    .method("requestClose", 0, |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        let rv = opt_str(cx, rt, call.arg(0))?;
        dialog_request_close(cx, rt, n, rv, false, None)?;
        UNDEF
    })
}
