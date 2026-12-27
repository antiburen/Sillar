//! Popover (HTML): el atributo `popover`, `showPopover`/`hidePopover`/`togglePopover`, los
//! eventos `beforetoggle` y `toggle`, `:popover-open`, los botones con `popovertarget` y el
//! cierre ligero de los `auto` (clic fuera o Escape). Abierto, el elemento esta en la capa
//! superior.
//!
//! Simplificaciones (ver docs/estado/webapi.md): `hint` se trata como `auto`; el ancestro de un
//! popover es el popover abierto mas cercano en el arbol o el de su boton; no se devuelve el
//! foco al cerrar.

use crate::closewatch::{self, Watch};
use crate::command;
use sillar_dom::{Document, NodeId};
use sillar_js::{CallInfo, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res, UNDEF};
use sillar_webapi_core::domcore::get_attr;
use sillar_webapi_core::element::this_element;
use sillar_webapi_core::events::{self, Tgt};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::popover::is_open;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Auto,
    Manual,
}

fn kind(d: &Document, n: NodeId) -> Option<Kind> {
    let e = d.element(n).filter(|e| e.namespace == sillar_dom::Namespace::Html)?;
    let v = e.attr("popover")?;
    Some(if v.is_empty() || v.eq_ignore_ascii_case("auto") || v.eq_ignore_ascii_case("hint") { Kind::Auto } else { Kind::Manual })
}

/// Antes de poner `n` a pantalla completa se cierran los popovers `auto` que no lo contienen.
pub(crate) fn hide_for_fullscreen(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<()> {
    let stack = auto_stack(cx);
    let keep = open_ancestor(cx, n, &stack);
    hide_until(cx, rt, keep, true)
}

fn set_open(cx: &Cx, rt: &mut Runtime, n: NodeId, open: bool, invoker: Option<NodeId>) -> Res<()> {
    let auto = kind(&cx.doc(), n) == Some(Kind::Auto);
    {
        let mut s = cx.s.borrow_mut();
        if open {
            s.enter_layer(n);
        }
        let x = s.node_extra.entry(n).or_default();
        x.popover_open = open;
        x.popover_invoker = if open { invoker } else { None };
    }
    {
        let mut p = cx.page.borrow_mut();
        p.popovers.retain(|&x| x != n);
        if open {
            p.popovers.push(n);
        }
    }
    // El estilo depende de `:popover-open`.
    sillar_webapi_core::forms::state_changed(cx, rt, n);
    // Los `auto` los cierra tambien Escape.
    if open && auto { closewatch::add(cx, rt, Watch::Popover(n)) } else { closewatch::remove(cx, rt, Watch::Popover(n)) }
}

pub(crate) fn is_popover(d: &Document, n: NodeId) -> bool {
    kind(d, n).is_some()
}

/// Popovers `auto` abiertos, del mas antiguo al mas reciente.
fn auto_stack(cx: &Cx) -> Vec<NodeId> {
    let list = cx.page.borrow().popovers.clone();
    let d = cx.doc();
    list.into_iter().filter(|&n| kind(&d, n) == Some(Kind::Auto) && d.is_connected(n)).collect()
}

/// Popover `auto` abierto que contiene a `n` (en el arbol, o por el boton que lo abrio).
fn open_ancestor(cx: &Cx, n: NodeId, stack: &[NodeId]) -> Option<NodeId> {
    let d = cx.doc();
    let s = cx.s.borrow();
    for a in d.ancestors(n) {
        if stack.contains(&a) {
            return Some(a);
        }
    }
    // Un popover abierto cuyo boton esta dentro de `n`'s ancestros no cuenta; si `n` esta dentro
    // del boton de alguno, se queda abierto ese.
    stack.iter().rev().copied().find(|&p| s.node_extra.get(&p).and_then(|x| x.popover_invoker).is_some_and(|i| i == n || d.ancestors(n).any(|a| a == i)))
}

/// Cierra los popovers `auto` abiertos por encima de `keep` (todos si es `None`).
fn hide_until(cx: &Cx, rt: &mut Runtime, keep: Option<NodeId>, events: bool) -> Res<()> {
    loop {
        let stack = auto_stack(cx);
        let Some(&top) = stack.last() else { return Ok(()) };
        if Some(top) == keep {
            return Ok(());
        }
        hide(cx, rt, top, events, false)?;
        if is_open(cx, top) {
            // Un script lo volvio a abrir: no se insiste.
            return Ok(());
        }
    }
}

pub(crate) fn toggle_event(cx: &Cx, rt: &mut Runtime, n: NodeId, old: &str, new: &str, cancelable: bool, source: Option<NodeId>) -> Res<bool> {
    let w = cx.wrap(rt, n)?;
    let (ev, d) = events::new_trusted_event(cx, rt, "ToggleEvent", "beforetoggle", false, cancelable)?;
    events::with_event(cx, d, |e| {
        e.set_str("oldState", Some(old.into()));
        e.set_str("newState", Some(new.into()));
    });
    let source = cx.wrap_opt(rt, source)?;
    cx.slot_set(rt, ev, "source", source)?;
    events::dispatch(cx, rt, Tgt::Node(n), w, ev, d)
}

fn check(cx: &Cx, rt: &mut Runtime, n: NodeId, showing: bool, throw: bool) -> Res<bool> {
    let err = |cx: &Cx, rt: &mut Runtime, name: &str, msg: &str| if throw { Err(dom_err(cx, rt, name, msg)) } else { Ok(false) };
    if kind(&cx.doc(), n).is_none() {
        return err(cx, rt, "NotSupportedError", "Not supported on elements that do not have a valid value for the 'popover' attribute.");
    }
    if is_open(cx, n) != showing {
        return Ok(false);
    }
    if !cx.doc().is_connected(n) {
        return err(cx, rt, "InvalidStateError", "Invalid on disconnected popover elements.");
    }
    let d = cx.doc();
    if d.element(n).is_some_and(|e| e.is_html("dialog")) && d.element(n).and_then(|e| e.attr("open")).is_some() && !showing {
        drop(d);
        return err(cx, rt, "InvalidStateError", "The dialog is already open.");
    }
    Ok(true)
}

/// "show popover".
pub(crate) fn show(cx: &Cx, rt: &mut Runtime, n: NodeId, throw: bool, invoker: Option<NodeId>) -> Res<()> {
    if !check(cx, rt, n, false, throw)? {
        return Ok(());
    }
    if !toggle_event(cx, rt, n, "closed", "open", true, invoker)? || !check(cx, rt, n, false, throw)? {
        return Ok(());
    }
    if kind(&cx.doc(), n) == Some(Kind::Auto) {
        let stack = auto_stack(cx);
        let anc = match invoker {
            Some(i) => open_ancestor(cx, i, &stack).or_else(|| open_ancestor(cx, n, &stack)),
            None => open_ancestor(cx, n, &stack),
        };
        hide_until(cx, rt, anc, true)?;
        if !check(cx, rt, n, false, throw)? {
            return Ok(());
        }
    }
    set_open(cx, rt, n, true, invoker)?;
    queue_toggle(cx, rt, n, "closed", "open", invoker)?;
    Ok(())
}

/// `toggle`: los cambios seguidos se funden en uno, con el estado de antes del primero y la
/// posicion en la cola del ultimo.
pub(crate) fn queue_toggle(cx: &Cx, rt: &mut Runtime, n: NodeId, old: &'static str, new: &'static str, source: Option<NodeId>) -> Res<()> {
    let (seq, old) = {
        let mut s = cx.s.borrow_mut();
        let x = s.node_extra.entry(n).or_default();
        x.popover_toggle.0 = x.popover_toggle.0.wrapping_add(1);
        let first = *x.popover_toggle.1.get_or_insert(old);
        (x.popover_toggle.0, first)
    };
    let w = cx.wrap(rt, n)?;
    let r = rt.root(w);
    let source = cx.wrap_opt(rt, source)?;
    let source = rt.root(source);
    sillar_webapi_core::eventloop::queue_task(
        cx,
        Box::new(move |cx, rt| {
            let w = r.get(rt);
            let Some(n) = cx.node_of(rt, w) else { return Ok(()) };
            {
                let mut s = cx.s.borrow_mut();
                let x = s.node_extra.entry(n).or_default();
                if x.popover_toggle.0 != seq {
                    return Ok(());
                }
                x.popover_toggle.1 = None;
            }
            let (ev, d) = events::new_trusted_event(cx, rt, "ToggleEvent", "toggle", false, false)?;
            events::with_event(cx, d, |e| {
                e.set_str("oldState", Some(old.into()));
                e.set_str("newState", Some(new.into()));
            });
            let source = source.get(rt);
            cx.slot_set(rt, ev, "source", source)?;
            events::dispatch(cx, rt, Tgt::Node(n), w, ev, d)?;
            Ok(())
        }),
    );
    Ok(())
}

/// "hide popover".
pub(crate) fn hide(cx: &Cx, rt: &mut Runtime, n: NodeId, events: bool, throw: bool) -> Res<()> {
    hide_from(cx, rt, n, events, throw, None)
}

/// Como [`hide`], a peticion del boton `source`.
pub(crate) fn hide_from(cx: &Cx, rt: &mut Runtime, n: NodeId, events: bool, throw: bool, source: Option<NodeId>) -> Res<()> {
    if !check(cx, rt, n, true, throw)? {
        return Ok(());
    }
    if kind(&cx.doc(), n) == Some(Kind::Auto) {
        let stack = auto_stack(cx);
        if stack.contains(&n) {
            hide_until(cx, rt, Some(n), events)?;
        }
    }
    if events {
        toggle_event(cx, rt, n, "open", "closed", false, source)?;
        if !is_open(cx, n) {
            return Ok(());
        }
    }
    set_open(cx, rt, n, false, None)?;
    if events {
        queue_toggle(cx, rt, n, "open", "closed", source)?;
    }
    Ok(())
}

/// Un elemento salio del documento: sus popovers abiertos se cierran sin eventos.
pub(crate) fn removed(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let list = cx.page.borrow().popovers.clone();
    for n in list {
        if !cx.doc().is_connected(n) {
            set_open(cx, rt, n, false, None)?;
        }
    }
    Ok(())
}

/// Cambio el atributo `popover` de un popover abierto: se cierra.
pub(crate) fn attribute_changed(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<()> {
    if is_open(cx, n) {
        if kind(&cx.doc(), n).is_none() {
            set_open(cx, rt, n, false, None)?;
            return Ok(());
        }
        hide(cx, rt, n, true, false)?;
    }
    Ok(())
}

/// HTML «light dismiss»: el usuario pulsa o suelta en `target`. Al soltar se cierran los `auto` que
/// no contienen el punto, si se pulso en el mismo sitio (dentro del mismo o fuera de todos); como
/// Chrome, despues de `mouseup` (`release`). Los dialogos, antes de `pointerup`.
pub(crate) fn light_dismiss(cx: &Cx, rt: &mut Runtime, event: &str, target: Option<NodeId>, at: Option<(f64, f64)>) -> Res<()> {
    if event != "release" {
        crate::dialog::dialog_light_dismiss(cx, rt, event == "pointerup", target, at)?;
    }
    if event == "pointerup" {
        return Ok(());
    }
    let stack = auto_stack(cx);
    if stack.is_empty() {
        return Ok(());
    }
    let clicked = target.and_then(|t| if stack.contains(&t) { Some(t) } else { open_ancestor(cx, t, &stack) });
    if event == "pointerdown" {
        cx.s.borrow_mut().popover_pointerdown = clicked;
        return Ok(());
    }
    let pressed = cx.s.borrow_mut().popover_pointerdown.take();
    if pressed != clicked {
        return Ok(());
    }
    hide_until(cx, rt, clicked, true)
}

/// Activacion de un boton con `popovertarget`. Devuelve si lo atendio.
pub(crate) fn invoke(cx: &Cx, rt: &mut Runtime, button: NodeId) -> Res<bool> {
    let Some(target) = target_of(cx, rt, button)? else { return Ok(false) };
    let action = get_attr(&cx.doc(), button, "popovertargetaction").unwrap_or_default().to_ascii_lowercase();
    let open = is_open(cx, target);
    match action.as_str() {
        "show" if !open => show(cx, rt, target, false, Some(button))?,
        "hide" if open => hide_from(cx, rt, target, true, false, Some(button))?,
        "show" | "hide" => {}
        _ if open => hide_from(cx, rt, target, true, false, Some(button))?,
        _ => show(cx, rt, target, false, Some(button))?,
    }
    Ok(true)
}

fn target_of(cx: &Cx, rt: &mut Runtime, button: NodeId) -> Res<Option<NodeId>> {
    if sillar_webapi_core::forms::is_disabled(&cx.doc(), button) {
        return Ok(None);
    }
    let t = command::reference(cx, rt, button, "popovertarget")?;
    Ok(t.filter(|&t| is_popover(&cx.doc(), t)))
}

fn this_popover(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<NodeId> {
    this_element(cx, rt, call)
}

/// Miembros de `HTMLElement`.
pub(crate) fn element_members(c: Cls) -> Cls {
    c.accessor(
        "popover",
        |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let v = get_attr(&cx.doc(), n, "popover");
            match v {
                None => Ok(Value::NULL),
                Some(v) if v.is_empty() || v.eq_ignore_ascii_case("auto") => sv(rt, "auto"),
                Some(v) if v.eq_ignore_ascii_case("hint") => sv(rt, "hint"),
                Some(_) => sv(rt, "manual"),
            }
        },
        |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            if call.arg(0).is_null() {
                sillar_webapi_core::domcore::remove_attribute(cx, rt, n, None, "popover")?;
            } else {
                let v = arg_str(cx, rt, call, 0)?;
                sillar_webapi_core::domcore::set_attribute(cx, rt, n, None, None, "popover", &v)?;
            }
            UNDEF
        },
    )
    .method("showPopover", 0, |cx, rt, call| {
        let n = this_popover(cx, rt, call)?;
        let source = options_source(cx, rt, call.arg(0))?;
        show(cx, rt, n, true, source)?;
        UNDEF
    })
    .method("hidePopover", 0, |cx, rt, call| {
        let n = this_popover(cx, rt, call)?;
        hide(cx, rt, n, true, true)?;
        UNDEF
    })
    .method("togglePopover", 0, |cx, rt, call| {
        let n = this_popover(cx, rt, call)?;
        let a = call.arg(0);
        let (force, source) = if a.is_object() {
            let f = rt.get_property(a, "force").map_err(|e| cx.jerr(e))?;
            (if f.is_undefined() { None } else { Some(to_bool(rt, f)) }, options_source(cx, rt, a)?)
        } else if a.is_undefined() {
            (None, None)
        } else {
            (Some(to_bool(rt, a)), None)
        };
        let open = is_open(cx, n);
        if open && force != Some(true) {
            hide(cx, rt, n, true, true)?;
        } else if !open && force != Some(false) {
            show(cx, rt, n, true, source)?;
        } else {
            // Comprueba que sea un popover valido aunque no cambie nada.
            check(cx, rt, n, open, true)?;
        }
        boolean(is_open(cx, n))
    })
}

fn options_source(cx: &Cx, rt: &mut Runtime, o: Value) -> Res<Option<NodeId>> {
    if !o.is_object() {
        return Ok(None);
    }
    let s = rt.get_property(o, "source").map_err(|e| cx.jerr(e))?;
    Ok(cx.node_of(rt, s))
}

/// `popoverTargetElement` de botones y entradas.
pub(crate) fn invoker_members(c: Cls) -> Cls {
    c.accessor(
        "popoverTargetElement",
        |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let t = command::reference(cx, rt, n, "popovertarget")?.filter(|&t| is_popover(&cx.doc(), t));
            cx.wrap_opt(rt, t)
        },
        |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            command::set_reference(cx, rt, call.this, n, "popoverTargetElement", "popovertarget", call.arg(0))?;
            UNDEF
        },
    )
}
