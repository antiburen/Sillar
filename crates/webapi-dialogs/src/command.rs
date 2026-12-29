//! Botones con `commandfor`/`command` (HTML): `commandForElement`, `command`, el evento `command`
//! y lo que hace cada orden con popovers y dialogos. Tambien la referencia a un elemento que
//! comparten con `popovertarget`.

use crate::popover;
use sillar_dom::NodeId;
use sillar_js::{CallInfo, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res, UNDEF};
use sillar_webapi_core::domcore::{self, get_attr, has_attr};
use sillar_webapi_core::element::this_element;
use sillar_webapi_core::events::{self, Tgt};
use sillar_webapi_core::forms::{form_owner, html_is};
use sillar_webapi_core::popover::is_open;

/// El tipo de un `<button>`: sin un `type` conocido es de envio, salvo que lleve una orden.
pub(crate) fn button_type(d: &sillar_dom::Document, n: NodeId) -> &'static str {
    let t = d.attr(n, "type").unwrap_or_default();
    match ["submit", "reset", "button"].into_iter().find(|k| t.eq_ignore_ascii_case(k)) {
        Some(k) => k,
        None if has_attr(d, n, "command") || has_attr(d, n, "commandfor") => "button",
        None => "submit",
    }
}

const COMMANDS: [&str; 6] = ["toggle-popover", "show-popover", "hide-popover", "close", "request-close", "show-modal"];

/// La orden del atributo `command`: una propia (`--x`) tal cual, una conocida en minusculas, o "".
fn command_of(d: &sillar_dom::Document, n: NodeId) -> String {
    let v = d.attr(n, "command").unwrap_or_default();
    if v.starts_with("--") {
        return v.to_string();
    }
    COMMANDS.into_iter().find(|c| v.eq_ignore_ascii_case(c)).unwrap_or_default().to_string()
}

/// Se puede citar `target` desde `el`: esta en su arbol o en uno que lo contiene.
fn in_scope(d: &sillar_dom::Document, el: NodeId, target: NodeId) -> bool {
    let wanted = d.root_of(target);
    let mut root = d.root_of(el);
    while root != wanted {
        let Some(host) = d.shadow_host(root) else { return false };
        root = d.root_of(host);
    }
    true
}

/// El elemento al que `el` se refiere por `attr`: el que le puso un script o el de ese `id`.
pub(crate) fn reference(cx: &Cx, rt: &mut Runtime, el: NodeId, attr: &str) -> Res<Option<NodeId>> {
    let w = cx.wrap(rt, el)?;
    // La ranura que el nucleo olvida al escribir el atributo.
    let explicit = cx.slot_get(rt, w, &format!("aria!{attr}"))?;
    let d = cx.doc();
    if explicit.is_object() {
        return Ok(cx.node_of(rt, explicit).filter(|&n| d.element(n).is_some() && in_scope(&d, el, n)));
    }
    let Some(id) = d.attr(el, attr).filter(|s| !s.is_empty()) else { return Ok(None) };
    Ok(d.element_by_id_in(d.root_of(el), id))
}

/// Asigna `v` a la referencia `prop` (atributo `attr`) del boton `this`.
pub(crate) fn set_reference(cx: &Cx, rt: &mut Runtime, this: Value, n: NodeId, prop: &str, attr: &str, v: Value) -> Res<()> {
    if v.is_nullish() {
        domcore::remove_attribute(cx, rt, n, None, attr)?;
        return Ok(());
    }
    // Uno de otro documento del mismo origen vale (el getter no lo da: no esta a su alcance).
    let home = sillar_webapi_core::blank::holder(cx, rt, v);
    let mine = cx.node_of(rt, v).map(|t| cx.doc().element(t).is_some());
    if mine.or_else(|| home.node_of(rt, v).map(|t| home.doc().element(t).is_some())) != Some(true) {
        let interface = if html_is(&cx.doc(), n, "input") { "HTMLInputElement" } else { "HTMLButtonElement" };
        return Err(cx.type_error(rt, &format!("Failed to set the '{prop}' property on '{interface}': Failed to convert value to 'Element'.")));
    }
    // Primero el atributo vacio, que olvida el anterior.
    domcore::set_attribute(cx, rt, n, None, None, attr, "")?;
    cx.slot_set(rt, this, &format!("aria!{attr}"), v)
}

/// Miembros de `HTMLButtonElement`.
pub(crate) fn button_members(c: Cls) -> Cls {
    c.accessor(
        "type",
        |cx, rt, call| {
            let n = this_button(cx, rt, call)?;
            let t = button_type(&cx.doc(), n);
            sv(rt, t)
        },
        |cx, rt, call| {
            let n = this_button(cx, rt, call)?;
            let v = arg_str(cx, rt, call, 0)?;
            domcore::set_attribute(cx, rt, n, None, None, "type", &v)?;
            UNDEF
        },
    )
    .accessor(
        "command",
        |cx, rt, call| {
            let n = this_button(cx, rt, call)?;
            let v = command_of(&cx.doc(), n);
            sv(rt, &v)
        },
        |cx, rt, call| {
            let n = this_button(cx, rt, call)?;
            let v = arg_str(cx, rt, call, 0)?;
            domcore::set_attribute(cx, rt, n, None, None, "command", &v)?;
            UNDEF
        },
    )
    .accessor(
        "commandForElement",
        |cx, rt, call| {
            let n = this_button(cx, rt, call)?;
            let t = reference(cx, rt, n, "commandfor")?;
            cx.wrap_opt(rt, t)
        },
        |cx, rt, call| {
            let n = this_button(cx, rt, call)?;
            set_reference(cx, rt, call.this, n, "commandForElement", "commandfor", call.arg(0))?;
            UNDEF
        },
    )
}

fn this_button(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<NodeId> {
    let n = this_element(cx, rt, call)?;
    if !html_is(&cx.doc(), n, "button") {
        return Err(cx.type_error(rt, "Illegal invocation"));
    }
    Ok(n)
}

/// Lo que hace pulsar un boton que no envia ni restablece: la orden de `commandfor` o, sin ella,
/// `popovertarget`.
pub(crate) fn activate(cx: &Cx, rt: &mut Runtime, button: NodeId) -> Res<()> {
    if form_owner(cx, &cx.doc(), button).is_some() {
        let explicit = cx.doc().attr(button, "type").is_some_and(|t| t.eq_ignore_ascii_case("button"));
        // En un formulario, un boton con orden y sin `type` no hace nada.
        if !explicit {
            return Ok(());
        }
    }
    let Some(target) = reference(cx, rt, button, "commandfor")? else {
        popover::invoke(cx, rt, button)?;
        return Ok(());
    };
    let command = command_of(&cx.doc(), button);
    let custom = command.starts_with("--");
    let valid = custom || {
        let d = cx.doc();
        match command.as_str() {
            "toggle-popover" | "show-popover" | "hide-popover" => popover::is_popover(&d, target),
            "close" | "request-close" | "show-modal" => html_is(&d, target, "dialog"),
            _ => false,
        }
    };
    if !valid {
        return Ok(());
    }
    let source = cx.wrap(rt, button)?;
    let (ev, d) = events::new_trusted_event(cx, rt, "CommandEvent", "command", false, true)?;
    events::with_event(cx, d, |e| {
        e.composed = true;
        e.set_str("command", Some(command.as_str().into()));
    });
    cx.slot_set(rt, ev, "source", source)?;
    let tv = cx.wrap(rt, target)?;
    if !events::dispatch(cx, rt, Tgt::Node(target), tv, ev, d)? || custom || !cx.doc().is_connected(target) {
        return Ok(());
    }
    run(cx, rt, button, target, &command)
}

fn run(cx: &Cx, rt: &mut Runtime, button: NodeId, target: NodeId, command: &str) -> Res<()> {
    let source = Some(button);
    let value = get_attr(&cx.doc(), button, "value");
    match command {
        "toggle-popover" | "show-popover" | "hide-popover" => {
            let open = is_open(cx, target);
            if open && command != "show-popover" {
                popover::hide_from(cx, rt, target, true, false, source)?;
            } else if !open && command != "hide-popover" {
                popover::show(cx, rt, target, false, source)?;
            }
        }
        "close" => crate::dialog::close_dialog(cx, rt, target, value, source)?,
        "request-close" => {
            crate::dialog::dialog_request_close(cx, rt, target, value, false, source)?;
        }
        "show-modal" => {
            let usable = {
                let d = cx.doc();
                !has_attr(&d, target, "open") && d.is_connected(target)
            };
            if usable && !is_open(cx, target) {
                crate::dialog::show_dialog(cx, rt, target, true, source)?;
            }
        }
        _ => {}
    }
    Ok(())
}
