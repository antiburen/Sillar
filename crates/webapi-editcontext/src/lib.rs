//! `EditContext` (w3c.github.io/edit-context), solo en ventanas: `HTMLElement.editContext`, sus
//! interfaces (en `editcontext.js`, que se carga al usarse) y lo que el usuario escribe en un
//! elemento que tiene uno. La marca de que un elemento lo tiene esta en el DOM
//! (`Document::has_edit_context`), que es lo que mira el motor.
//!
//! El `beforeinput` en el elemento lo da quien edita (`editing.js` de la fachada); aqui, lo que le
//! pasa despues al `EditContext`.
//!
//! Interno de sillar-webapi: la fachada lo engancha y lo registra.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use sillar_dom::{Namespace, NodeId};
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::{call, define_native, get, to_str};
use sillar_webapi_core::blank::holder;
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::events;
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_host::host::Rect;
use std::rc::Rc;

/// Las interfaces que publica en la ventana.
const NAMES: [&str; 5] = ["EditContext", "TextFormat", "TextUpdateEvent", "TextFormatUpdateEvent", "CharacterBoundsUpdateEvent"];
/// Donde guarda la ventana el objeto del guion.
const API: &str = "editContextApi";
/// El registro (del guion) de un `EditContext` con una composicion a medias en esta ventana.
const COMPOSING: &str = "editContextComposing";
/// Ranura de un `EditContext`: su registro. Ranura de un elemento: su `EditContext`.
const RECORD: &str = "editContextRecord";
const SLOT: &str = "editContext";

/// Los globales y `HTMLElement.editContext`. No evalua el guion hasta que se usan.
#[doc(hidden)]
pub fn install(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    let global = rt.global_object();
    // Solo en las ventanas. Al montar un worker se llama con su global ya sin `Document`, antes de
    // que `is_worker` lo diga.
    if sillar_webapi_core::worker::is_worker(cx) || !rt.has_property(global, "Document").map_err(|e| cx.jerr(e))? {
        return Ok(());
    }
    for name in NAMES {
        let c = cx.clone();
        rt.define_lazy_property(global, name, false, move |rt, _| {
            let api = load(&c, rt)?;
            get(&c, rt, api, name)
        })
        .map_err(|e| cx.jerr(e))?;
    }
    let c = cx.clone();
    rt.when_built(cx.c().get("HTMLElement"), move |rt, _, proto| {
        let get_c = c.clone();
        let g = rt.new_function("get editContext", 0, move |rt, call| edit_context(&get_c, rt, call));
        let keep = rt.root(g);
        let set_c = c.clone();
        let s = rt.new_function("set editContext", 1, move |rt, call| set_edit_context(&set_c, rt, call));
        // En un prototipo recien hecho no puede fallar.
        let _ = rt.define_accessor(proto, "editContext", g, s);
        drop(keep);
    });
    Ok(())
}

fn load(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<Value> {
    let done = cx.misc(rt, API);
    if !done.is_undefined() {
        return Ok(done);
    }
    let init = rt.eval_internal(include_str!("editcontext.js"), "sillar:editcontext").map_err(|e| cx.jerr(e))?;
    let keep_init = rt.root(init);
    let n = rt.object();
    let keep = rt.root(n);
    type Native = fn(&Rc<Cx>, &mut Runtime, &CallInfo) -> HostResult;
    let natives: [(&str, u32, Native); 8] = [
        ("readRect", 1, read_rect),
        ("domRect", 4, dom_rect),
        ("register", 2, register),
        ("trusted", 1, trusted),
        ("dispatch", 2, dispatch),
        ("composition", 3, composition),
        ("area", 5, area),
        ("span", 3, span),
    ];
    for (name, arity, f) in natives {
        let c = cx.clone();
        let v = rt.new_function(name, arity, move |rt, call| f(&c, rt, call));
        define_native(cx, rt, n, name, v, false)?;
    }
    let originals = cx.misc(rt, "originals");
    let originals = call(cx, rt, originals, Value::UNDEFINED, &[])?;
    let api = call(cx, rt, init, Value::UNDEFINED, &[n, originals])?;
    for name in NAMES {
        let class = get(cx, rt, api, name)?;
        rt.shape_interface(class).map_err(|e| cx.jerr(e))?;
    }
    cx.set_misc(rt, API, api);
    drop((keep, keep_init));
    Ok(api)
}

/// El elemento de HTML de `v`, con la ventana que lo entiende.
fn element<R>(cx: &Cx, rt: &mut Runtime, v: Value, f: impl FnOnce(&Cx, &mut Runtime, NodeId) -> Res<R>) -> Res<R> {
    let at = holder(cx, rt, v);
    let n = at.node_of(rt, v).filter(|&n| at.doc().element(n).is_some_and(|e| e.namespace == Namespace::Html));
    let Some(n) = n else { return Err(cx.type_error(rt, "Illegal invocation")) };
    f(&at, rt, n)
}

fn edit_context(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    element(cx, rt, c.this, |at, rt, _| {
        let v = at.slot_get(rt, c.this, SLOT)?;
        Ok(if v.is_object() { v } else { Value::NULL })
    })
}

/// El registro del `EditContext` `v`, si lo es.
fn record(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<Option<Value>> {
    if !v.is_object() {
        return Ok(None);
    }
    let at = holder(cx, rt, v);
    let rec = at.slot_get(rt, v, RECORD)?;
    Ok(Some(rec).filter(|r| r.is_object()))
}

/// Llama al metodo `name` del registro (una funcion del guion, de su ventana).
fn method(cx: &Cx, rt: &mut Runtime, rec: Value, name: &str, args: &[Value]) -> Res<Value> {
    let f = get(cx, rt, rec, name)?;
    call(cx, rt, f, Value::UNDEFINED, args)
}

/// Los pasos del escritor de `editContext`.
fn set_edit_context(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    let value = c.arg(0);
    element(cx, rt, c.this, |at, rt, n| {
        let valid = {
            let d = at.doc();
            d.element(n).is_some_and(|e| e.is_html("canvas") || sillar_dom::can_host_shadow(e.namespace, &e.name.as_str()))
        };
        if !valid {
            return Err(dom_err(
                at,
                rt,
                "NotSupportedError",
                "Failed to set the 'editContext' property on 'HTMLElement': This element does not support EditContext",
            ));
        }
        let rec = match record(cx, rt, value)? {
            Some(rec) => Some(rec),
            None if value.is_nullish() => None,
            None => return Err(at.type_error(rt, "Failed to set the 'editContext' property on 'HTMLElement': Failed to convert value to 'EditContext'.")),
        };
        if let Some(rec) = rec {
            let taken = get(cx, rt, rec, "element")?;
            if taken.is_object() {
                if rt.strict_equals(taken, c.this) {
                    return Ok(Value::UNDEFINED);
                }
                return Err(dom_err(
                    at,
                    rt,
                    "NotSupportedError",
                    "Failed to set the 'editContext' property on 'HTMLElement': This EditContext is already associated with another element",
                ));
            }
        }
        let old = at.slot_get(rt, c.this, SLOT)?;
        if let Some(old) = record(cx, rt, old)? {
            // Si se componia en el, se acaba antes de soltarlo; sus oyentes pueden cambiar esto.
            method(cx, rt, old, "end", &[])?;
            let now = at.slot_get(rt, c.this, SLOT)?;
            if let Some(rec) = rec {
                let taken = get(cx, rt, rec, "element")?;
                if taken.is_object() && !rt.strict_equals(taken, c.this) {
                    return Err(dom_err(
                        at,
                        rt,
                        "NotSupportedError",
                        "Failed to set the 'editContext' property on 'HTMLElement': This EditContext is already associated with another element",
                    ));
                }
            }
            if let Some(now) = record(cx, rt, now)? {
                rt.define_property(now, "element", Value::NULL, true).map_err(|e| at.jerr(e))?;
            }
        }
        at.slot_set(rt, c.this, SLOT, if rec.is_some() { value } else { Value::NULL })?;
        at.doc_mut().set_edit_context(n, rec.is_some());
        if let Some(rec) = rec {
            rt.define_property(rec, "element", c.this, true).map_err(|e| at.jerr(e))?;
            method(cx, rt, rec, "place", &[])?;
        }
        Ok(Value::UNDEFINED)
    })
}

/// El elemento en el que actua la entrada del usuario por tener un `EditContext`: la raiz editable
/// de lo que tiene el foco, salvo que este sea un campo de texto, que escribe en lo suyo.
#[doc(hidden)]
pub fn active_host(cx: &Cx) -> Option<NodeId> {
    let focused = cx.page.borrow().focused?;
    let d = cx.doc();
    if !d.is_connected(focused) || d.element(focused).is_some_and(|e| e.is_html("input") || e.is_html("textarea") || e.is_html("select")) {
        return None;
    }
    sillar_webapi_core::elements::editing_host_of(&d, focused).filter(|&h| d.has_edit_context(h))
}

/// El registro del `EditContext` de `host`.
fn record_of(cx: &Cx, rt: &mut Runtime, host: NodeId) -> Res<Option<Value>> {
    let w = cx.wrap(rt, host)?;
    let ec = cx.slot_get(rt, w, SLOT)?;
    record(cx, rt, ec)
}

/// Lo que el usuario escribe o borra en `host` (`active_host`), tras su `beforeinput`.
#[doc(hidden)]
pub fn input(cx: &Cx, rt: &mut Runtime, host: NodeId, kind: Value, data: Value) -> Res<()> {
    if let Some(rec) = record_of(cx, rt, host)? {
        method(cx, rt, rec, "input", &[kind, data])?;
    }
    Ok(())
}

/// Composicion con IME: el texto provisional o, con `done`, el definitivo; sin texto, se acaba la
/// que hubiera. `cursor`, en unidades UTF-16 dentro del texto; `before` avisa al elemento. `false`
/// si no hay `EditContext` que la atienda.
#[doc(hidden)]
pub fn compose(cx: &Cx, rt: &mut Runtime, text: Value, done: Value, cursor: Value, before: Value) -> Res<bool> {
    let going = cx.misc(rt, COMPOSING);
    let going = going.is_object().then_some(going);
    let host = active_host(cx);
    let rec = match host {
        Some(h) => record_of(cx, rt, h)?,
        None => None,
    };
    // La que se quedo a medias donde ya no se escribe.
    let mut ended = false;
    if let Some(old) = going
        && (text.is_null() || rec.is_none_or(|r| !rt.strict_equals(r, old)))
    {
        cx.set_misc(rt, COMPOSING, Value::UNDEFINED);
        method(cx, rt, old, "end", &[])?;
        ended = true;
    }
    let Some(rec) = rec else { return Ok(ended && text.is_null()) };
    if text.is_null() {
        return Ok(true);
    }
    // Antes de correr nada: un oyente que mueva el foco la acaba.
    cx.set_misc(rt, COMPOSING, rec);
    let still = method(cx, rt, rec, "compose", &[text, done, cursor, before])?;
    if !rt.to_boolean(still) {
        cx.set_misc(rt, COMPOSING, Value::UNDEFINED);
    }
    Ok(true)
}

/// `[x, y, ancho, alto]` de un `DOMRect` (no vale uno de solo lectura), o `null`.
fn read_rect(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    let v = c.arg(0);
    let at = holder(cx, rt, v);
    if at.own_data(rt, v).is_none_or(|(class, _)| class != at.c().get("DOMRect")) {
        return Ok(Value::NULL);
    }
    let mut sides = [Value::UNDEFINED; 4];
    // Los nombres con que `geometry.rs` guarda sus numeros.
    for (side, key) in sides.iter_mut().zip(["x", "y", "w", "h"]) {
        *side = at.slot_get(rt, v, key)?;
    }
    rt.array(&sides).map_err(|e| cx.jerr(e))
}

/// Un `DOMRect` nuevo con (x, y, ancho, alto).
fn dom_rect(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    let n = |i| c.arg(i).as_number().unwrap_or(0.0);
    let rect = Rect { x: n(0), y: n(1), width: n(2), height: n(3) };
    sillar_webapi_core::geometry::dom_rect(cx, rt, rect)
}

/// (`EditContext` recien creado, su registro).
fn register(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    cx.slot_set(rt, c.arg(0), RECORD, c.arg(1))?;
    Ok(Value::UNDEFINED)
}

/// Un evento de confianza al que el guion pone luego su clase.
fn trusted(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    let ty = to_str(cx, rt, c.arg(0))?;
    Ok(events::new_trusted_event(cx, rt, "Event", &ty, false, false)?.0)
}

/// (destino, evento de `trusted`).
fn dispatch(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    events::dispatch_trusted(cx, rt, c.arg(0), c.arg(1))?;
    Ok(Value::UNDEFINED)
}

/// (destino, nombre, `data`).
fn composition(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    let name = to_str(cx, rt, c.arg(1))?;
    let data = to_str(cx, rt, c.arg(2))?;
    let (ev, d) = events::new_trusted_event(cx, rt, "CompositionEvent", &name, true, &*name == "compositionstart")?;
    events::with_event(cx, d, |e| {
        e.composed = true;
        e.set_str("data", Some(data.as_str().into()));
    });
    let g = rt.global_object();
    cx.slot_set(rt, ev, "view", g)?;
    events::dispatch_trusted(cx, rt, c.arg(0), ev)?;
    Ok(Value::UNDEFINED)
}

/// (elemento, x, y, ancho, alto) en px CSS de la ventana: donde se escribe.
fn area(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    let v = c.arg(0);
    let at = holder(cx, rt, v);
    if let Some(n) = at.node_of(rt, v) {
        // Vienen de la pagina: finitos y acotados.
        let px = |i| c.arg(i).as_number().filter(|x| x.is_finite()).map_or(0.0, |x| x.clamp(-1e7, 1e7) as f32);
        let rect = [px(1), px(2), px(3).max(0.0), px(4).max(0.0)];
        at.doc_mut().set_edit_area(n, rect);
    }
    Ok(Value::UNDEFINED)
}

/// Unidades UTF-16 que se borran: la letra (un grupo de grafemas entero) o la palabra antes del
/// cursor (`before`) o despues (`after`).
fn span(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    let before = to_str(cx, rt, c.arg(0))?;
    let after = to_str(cx, rt, c.arg(1))?;
    let kind = to_str(cx, rt, c.arg(2))?;
    Ok(Value::number(units_to_delete(&before, &after, &kind) as f64))
}

fn units_to_delete(before: &str, after: &str, kind: &str) -> usize {
    use sillar_text::unicode::segment::{next_grapheme_boundary, prev_grapheme_boundary, word_left, word_right};
    let part = match kind {
        "deleteContentBackward" => &before[prev_grapheme_boundary(before, before.len())..],
        "deleteWordBackward" => &before[word_left(before, before.len())..],
        "deleteWordForward" => &after[..word_right(after, 0)],
        _ => &after[..next_grapheme_boundary(after, 0)],
    };
    part.encode_utf16().count()
}

#[cfg(test)]
mod tests {
    use super::units_to_delete;

    #[test]
    fn deletes_whole_graphemes_and_words() {
        // Una familia (tres personas unidas) y una letra con su acento aparte.
        let family = "a\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        assert_eq!(units_to_delete(family, "", "deleteContentBackward"), 8);
        assert_eq!(units_to_delete("cafe\u{301}", "", "deleteContentBackward"), 2);
        assert_eq!(units_to_delete("", "e\u{301}s", "deleteContentForward"), 2);
        assert_eq!(units_to_delete("hello world", "", "deleteWordBackward"), 5);
        assert_eq!(units_to_delete("", "hello world", "deleteWordForward"), 6);
        assert_eq!(units_to_delete("", "", "deleteContentBackward"), 0);
        assert_eq!(units_to_delete("", "", "deleteContentForward"), 0);
    }
}
