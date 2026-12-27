//! `document.startViewTransition()` y `ViewTransition` (transiciones de vista del mismo
//! documento). Las fases estan en `view_transition.js`, que no se carga hasta que se usa; capturar y
//! pintar son del motor, al que se llega por el anfitrion y que contesta con [`event`].
//!
//! Interno de sillar-webapi: la fachada lo engancha.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::{call, define_native, get, to_str};
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_host::view_transition::{ViewTransitionEvent, ViewTransitionRequest};
use std::rc::Rc;

/// Donde se guarda el objeto del guion.
const MISC: &str = "viewTransitionApi";

type Native = fn(&Rc<Cx>, &mut Runtime, &CallInfo) -> Res<Value>;

#[doc(hidden)]
pub fn install(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    let global = rt.global_object();
    // Solo en las ventanas. Al montar un worker se llama con su global ya sin `Document`, antes de
    // que `is_worker` lo diga.
    if sillar_webapi_core::worker::is_worker(cx) || !rt.has_property(global, "Document").map_err(|e| cx.jerr(e))? {
        return Ok(());
    }
    for name in ["ViewTransition", "ViewTransitionTypeSet"] {
        let c = cx.clone();
        rt.define_lazy_property(global, name, false, move |rt, _| {
            let api = load(&c, rt)?;
            get(&c, rt, api, name)
        })
        .map_err(|e| cx.jerr(e))?;
    }
    let c = cx.clone();
    rt.when_built(cx.c().get("Document"), move |rt, _, proto| {
        let c = c.clone();
        let inner = c.clone();
        let f = rt.new_function("startViewTransition", 0, move |rt, call| start(&inner, rt, call));
        // En un prototipo recien hecho no puede fallar. No es `define_native`: un documento en blanco
        // puede instalarlo otra vez en el mismo prototipo.
        let _ = rt.define_property(proto, "startViewTransition", f, true);
    });
    Ok(())
}

/// Lo que contesta el motor a la transicion `id`.
#[doc(hidden)]
pub fn event(cx: &Cx, rt: &mut Runtime, id: u32, event: ViewTransitionEvent) -> Res<()> {
    let api = cx.misc(rt, MISC);
    if api.is_undefined() {
        return Ok(());
    }
    use ViewTransitionEvent as E;
    let kind = match event {
        E::Update => 0,
        E::Ready => 1,
        E::Finished => 2,
        E::Invalid => 3,
        E::Timeout => 4,
        E::NoCapture => 5,
        E::NoStart => 6,
    };
    let f = get(cx, rt, api, "event")?;
    call(cx, rt, f, Value::UNDEFINED, &[Value::number(f64::from(id)), Value::number(f64::from(kind))])?;
    Ok(())
}

fn load(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<Value> {
    let done = cx.misc(rt, MISC);
    if !done.is_undefined() {
        return Ok(done);
    }
    let init = rt.eval_internal(include_str!("view_transition.js"), "sillar:view-transition").map_err(|e| cx.jerr(e))?;
    let n = rt.object();
    let keep = rt.root(n);
    let natives = [("start", 1, start_capture as Native), ("outbound", 1, outbound), ("inbound", 1, inbound), ("updated", 1, updated), ("skip", 1, skip)];
    for (name, arity, f) in natives.into_iter().chain([("mark", 2, mark as Native), ("hold", 2, hold), ("later", 1, later)]) {
        let c = cx.clone();
        let v = rt.new_function(name, arity, move |rt, call| f(&c, rt, call));
        define_native(cx, rt, n, name, v, false)?;
    }
    let originals = cx.misc(rt, "originals");
    let originals = call(cx, rt, originals, Value::UNDEFINED, &[])?;
    let api = call(cx, rt, init, Value::UNDEFINED, &[n, originals])?;
    for name in ["ViewTransition", "ViewTransitionTypeSet"] {
        let class = get(cx, rt, api, name)?;
        rt.shape_interface(class).map_err(|e| cx.jerr(e))?;
    }
    cx.set_misc(rt, MISC, api);
    // Para los constructores de sucesos que reciben una (`PageSwapEvent`, `PageRevealEvent`).
    let is = get(cx, rt, api, "isTransition")?;
    cx.set_misc(rt, "transitionIs", is);
    drop(keep);
    Ok(api)
}

/// `startViewTransition(cambio)` o `({ update, types })`; el argumento lo entiende el guion.
fn start(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    let node = sillar_webapi_core::document::this_doc(cx, rt, c)?;
    // Sin pantalla que mirar (documento oculto, en blanco o hecho por un script), solo cambia.
    let hidden = node != cx.doc().root() || cx.page.borrow().hidden || cx.dead.get() || sillar_webapi_core::blank::is_blank_frame(cx);
    let api = load(cx, rt)?;
    let f = get(cx, rt, api, "start")?;
    call(cx, rt, f, Value::UNDEFINED, &[c.arg(0), Value::boolean(hidden), c.this])
}

/// Lo que miran `:active-view-transition` y `:active-view-transition-type()`: con 0 se quita la
/// transicion, con 1 queda sin tipos, con 2 se anade uno y con 3 se quita.
fn mark(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> Res<Value> {
    let op = c.arg(0).as_number().map_or(0, |n| n as u8);
    if op > 1 {
        let name = to_str(cx, rt, c.arg(1))?;
        if !cx.doc_mut().set_view_transition_type(&name, op == 2) {
            return Ok(Value::UNDEFINED);
        }
    } else {
        cx.doc_mut().set_view_transition(op == 1);
    }
    send(cx, ViewTransitionRequest::Marked)
}

fn id(c: &CallInfo) -> u32 {
    c.arg(0).as_number().map_or(0, |n| n as u32)
}

fn send(cx: &Cx, request: ViewTransitionRequest) -> Res<Value> {
    cx.with_host(|h, d| h.view_transition(d, request));
    Ok(Value::UNDEFINED)
}

fn start_capture(cx: &Rc<Cx>, _: &mut Runtime, c: &CallInfo) -> Res<Value> {
    send(cx, ViewTransitionRequest::Start(id(c)))
}

fn outbound(cx: &Rc<Cx>, _: &mut Runtime, c: &CallInfo) -> Res<Value> {
    send(cx, ViewTransitionRequest::Outbound(id(c)))
}

/// La `ViewTransition` del documento que se deja por otro, con los `types` de su
/// `@view-transition`; la captura queda pedida. Sin elemento raiz no hay ninguna: `null`.
#[doc(hidden)]
pub fn leave(cx: &Rc<Cx>, rt: &mut Runtime, types: &[Box<str>]) -> Res<Value> {
    across(cx, rt, "leave", types)
}

/// La del documento que llega, para su `pagereveal`, con los `types` de su propia regla; el arbol
/// queda pedido. `null` sin elemento raiz o con otra transicion en marcha.
#[doc(hidden)]
pub fn arrive(cx: &Rc<Cx>, rt: &mut Runtime, types: &[Box<str>]) -> Res<Value> {
    across(cx, rt, "arrive", types)
}

fn across(cx: &Rc<Cx>, rt: &mut Runtime, side: &str, types: &[Box<str>]) -> Res<Value> {
    if cx.doc().document_element().is_none() {
        return Ok(Value::NULL);
    }
    let api = load(cx, rt)?;
    let list = rt.array(&[])?;
    let keep = rt.root(list);
    for (at, t) in (0u32..).zip(types) {
        let v = rt.string(t)?;
        rt.define_property(list, &at.to_string(), v, true).map_err(|e| cx.jerr(e))?;
    }
    let f = get(cx, rt, api, side)?;
    let root = cx.doc().root();
    let document = cx.wrap(rt, root)?;
    let made = call(cx, rt, f, Value::UNDEFINED, &[list, document]);
    drop(keep);
    made
}

fn inbound(cx: &Rc<Cx>, _: &mut Runtime, c: &CallInfo) -> Res<Value> {
    send(cx, ViewTransitionRequest::Inbound(id(c)))
}

fn updated(cx: &Rc<Cx>, _: &mut Runtime, c: &CallInfo) -> Res<Value> {
    send(cx, ViewTransitionRequest::Updated(id(c)))
}

fn skip(cx: &Rc<Cx>, _: &mut Runtime, c: &CallInfo) -> Res<Value> {
    send(cx, ViewTransitionRequest::Skip(id(c)))
}

fn hold(cx: &Rc<Cx>, _: &mut Runtime, c: &CallInfo) -> Res<Value> {
    send(cx, ViewTransitionRequest::Hold(id(c), c.arg(1).as_bool() == Some(true)))
}

/// Encola la llamada a la funcion como una tarea.
fn later(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> Res<Value> {
    let f = rt.root(c.arg(0));
    sillar_webapi_core::eventloop::queue_task(
        cx,
        Box::new(move |cx, rt| {
            let f = f.get(rt);
            call(cx, rt, f, Value::UNDEFINED, &[])?;
            Ok(())
        }),
    );
    Ok(Value::UNDEFINED)
}
