//! `document.startViewTransition()` y `ViewTransition` (transiciones de vista del mismo
//! documento). Las fases estan en `view_transition.js`, que no se carga hasta que se usa; capturar y
//! pintar son del motor, al que se llega por el anfitrion y que contesta con [`event`].
//!
//! Interno de rsm-webapi: la fachada lo engancha.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use rsm_js::{CallInfo, HostResult, Runtime, Value};
use rsm_webapi_core::bind::{call, define_native, get, is_callable};
use rsm_webapi_core::cx::{Cx, Res};
use rsm_webapi_host::view_transition::{ViewTransitionEvent, ViewTransitionRequest};
use std::rc::Rc;

/// Donde se guarda el objeto del guion.
const MISC: &str = "viewTransitionApi";

type Native = fn(&Rc<Cx>, &mut Runtime, &CallInfo) -> Res<Value>;

#[doc(hidden)]
pub fn install(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    let global = rt.global_object();
    // Solo en las ventanas. Al montar un worker se llama con su global ya sin `Document`, antes de
    // que `is_worker` lo diga.
    if rsm_webapi_core::worker::is_worker(cx) || !rt.has_property(global, "Document").map_err(|e| cx.jerr(e))? {
        return Ok(());
    }
    let c = cx.clone();
    rt.define_lazy_property(global, "ViewTransition", false, move |rt, _| {
        let api = load(&c, rt)?;
        get(&c, rt, api, "ViewTransition")
    })
    .map_err(|e| cx.jerr(e))?;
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
    let init = rt.eval_internal(include_str!("view_transition.js"), "rsm:view-transition").map_err(|e| cx.jerr(e))?;
    let n = rt.object();
    let keep = rt.root(n);
    for (name, arity, f) in [("start", 1, start_capture as Native), ("updated", 1, updated), ("skip", 1, skip), ("later", 1, later)] {
        let c = cx.clone();
        let v = rt.new_function(name, arity, move |rt, call| f(&c, rt, call));
        define_native(cx, rt, n, name, v, false)?;
    }
    let originals = cx.misc(rt, "originals");
    let originals = call(cx, rt, originals, Value::UNDEFINED, &[])?;
    let api = call(cx, rt, init, Value::UNDEFINED, &[n, originals])?;
    let class = get(cx, rt, api, "ViewTransition")?;
    rt.shape_interface(class).map_err(|e| cx.jerr(e))?;
    cx.set_misc(rt, MISC, api);
    drop(keep);
    Ok(api)
}

/// `startViewTransition(cambio)` o `({ update, types })`.
fn start(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    let node = rsm_webapi_core::document::this_doc(cx, rt, c)?;
    let arg = c.arg(0);
    let update = if is_callable(rt, arg) {
        arg
    } else if arg.is_undefined() || arg == Value::NULL {
        Value::NULL
    } else if arg.is_object() {
        let update = get(cx, rt, arg, "update")?;
        if update.is_undefined() { Value::NULL } else { update }
    } else {
        return Err(failed(cx, rt, "Overload resolution failed."));
    };
    if update != Value::NULL && !is_callable(rt, update) {
        return Err(failed(cx, rt, "Failed to read the 'update' property from 'ViewTransitionOptions': The given value is not a function."));
    }
    // Sin pantalla que mirar (documento oculto, en blanco o hecho por un script), solo cambia.
    let hidden = node != cx.doc().root() || cx.page.borrow().hidden || cx.dead.get() || rsm_webapi_core::blank::is_blank_frame(cx);
    let api = load(cx, rt)?;
    let f = get(cx, rt, api, "start")?;
    call(cx, rt, f, Value::UNDEFINED, &[update, Value::boolean(hidden)])
}

fn failed(cx: &Cx, rt: &mut Runtime, why: &str) -> Value {
    cx.type_error(rt, &format!("Failed to execute 'startViewTransition' on 'Document': {why}"))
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

fn updated(cx: &Rc<Cx>, _: &mut Runtime, c: &CallInfo) -> Res<Value> {
    send(cx, ViewTransitionRequest::Updated(id(c)))
}

fn skip(cx: &Rc<Cx>, _: &mut Runtime, c: &CallInfo) -> Res<Value> {
    send(cx, ViewTransitionRequest::Skip(id(c)))
}

/// Encola la llamada a la funcion como una tarea.
fn later(cx: &Rc<Cx>, rt: &mut Runtime, c: &CallInfo) -> Res<Value> {
    let f = rt.root(c.arg(0));
    rsm_webapi_core::eventloop::queue_task(
        cx,
        Box::new(move |cx, rt| {
            let f = f.get(rt);
            call(cx, rt, f, Value::UNDEFINED, &[])?;
            Ok(())
        }),
    );
    Ok(Value::UNDEFINED)
}
