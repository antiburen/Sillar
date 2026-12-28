//! Document Picture-in-Picture (WICG): `documentPictureInPicture`. La ventana es una emergente en
//! blanco del mismo runtime (ver `popup`) cuyo documento ensena el navegador en su ventana
//! flotante. Si se abre, donde y de que tamano lo decide el, y contesta con
//! [`WindowState::Pictured`] o, si no, con `Closed`.

use crate::{popup, windows, with};
use sillar_js::{CallInfo, HostResult, Rooted, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::events;
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::obj::ObjData;
use sillar_webapi_host::host::{PopupFeatures, WindowOp, WindowRef, WindowState};
use std::rc::Rc;

/// El objeto `documentPictureInPicture` de la ventana.
const MISC: &str = "documentPip";

/// Marca del objeto.
struct Manager;

#[derive(Default)]
pub(crate) struct Picture {
    /// La peticion sin contestar: clave, ventana y promesa.
    pending: Option<(u32, Rooted, Rooted)>,
    /// La ultima que se abrio: clave y ventana.
    last: Option<(u32, Rooted)>,
}

/// Define la interfaz y `window.documentPictureInPicture` donde el integrador la ofrece; donde
/// no, tampoco queda su suceso.
#[doc(hidden)] // para sillar-webapi
pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    let global = rt.global_object();
    let offered = !sillar_webapi_core::worker::is_worker(cx) && sillar_webapi_core::page::secure_context(cx) && cx.host().document_pip();
    if !offered {
        rt.delete_property(global, "DocumentPictureInPictureEvent").map_err(|e| cx.jerr(e))?;
        return Ok(());
    }
    let c = Cls::new(cx, "DocumentPictureInPicture").parent(reg.get("EventTarget")).method("requestWindow", 0, request).getter("window", current);
    events::handler_props(c, &["enter"]).obj(rt, reg);
    let c = cx.clone();
    rt.define_getter(global, "documentPictureInPicture", move |rt, _| manager(&c, rt)).map_err(|e| cx.jerr(e))
}

fn manager(cx: &Cx, rt: &mut Runtime) -> HostResult {
    let held = cx.misc(rt, MISC);
    if !held.is_undefined() {
        return Ok(held);
    }
    let class = cx.c().get("DocumentPictureInPicture");
    let o = cx.new_obj(rt, class, ObjData::area_new(Manager))?;
    cx.set_misc(rt, MISC, o);
    Ok(o)
}

fn check_this(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<()> {
    let data = cx.obj_data(rt, call.this);
    let ours = data.is_some_and(|d| cx.s.borrow().objs.get(d).and_then(ObjData::area::<Manager>).is_some());
    if ours { Ok(()) } else { Err(cx.type_error(rt, "Illegal invocation")) }
}

/// `window`: la ultima que se abrio, mientras siga abierta.
fn current(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    check_this(cx, rt, call)?;
    let last = with(cx, |s| s.picture.last.as_ref().map(|l| (l.0, l.1.get(rt))));
    Ok(last.filter(|l| !windows::is_closed(cx, &WindowRef::Popup(l.0))).map_or(Value::NULL, |l| l.1))
}

/// `requestWindow(options)`: todo lo que falla rechaza la promesa.
fn request(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let promise = rt.create_promise();
    let keep = rt.root(promise);
    let started = check_this(cx, rt, call).and_then(|()| start(cx, rt, call.arg(0), promise));
    if let Err(e) = started {
        rt.reject_promise_with(promise, e).map_err(|e| cx.jerr(e))?;
    }
    Ok(keep.get(rt))
}

struct Options {
    width: u64,
    height: u64,
    no_return: bool,
}

/// El diccionario `DocumentPictureInPictureOptions`, sus miembros por orden alfabetico.
fn options(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<Options> {
    if !v.is_nullish() && !v.is_object() {
        return Err(cx.type_error(rt, "The provided value is not of type 'DocumentPictureInPictureOptions'."));
    }
    let member = |rt: &mut Runtime, name: &str| if v.is_object() { get(cx, rt, v, name) } else { Ok(Value::UNDEFINED) };
    // `[EnforceRange] unsigned long long`.
    let length = |cx: &Cx, rt: &mut Runtime, name: &str, v: Value| -> Res<u64> {
        if v.is_undefined() {
            return Ok(0);
        }
        let n = to_num(cx, rt, v)?.trunc();
        if !(0.0..=9_007_199_254_740_991.0).contains(&n) {
            return Err(cx.type_error(rt, &format!("Failed to read the '{name}' property: Value is outside the 'unsigned long long' value range.")));
        }
        Ok(n as u64)
    };
    let v1 = member(rt, "disallowReturnToOpener")?;
    let no_return = rt.to_boolean(v1);
    let v2 = member(rt, "height")?;
    let height = length(cx, rt, "height", v2)?;
    // `preferInitialWindowPlacement`: la ventana nunca recuerda donde estuvo.
    member(rt, "preferInitialWindowPlacement")?;
    let v3 = member(rt, "width")?;
    let width = length(cx, rt, "width", v3)?;
    Ok(Options { width, height, no_return })
}

fn start(cx: &Cx, rt: &mut Runtime, arg: Value, promise: Value) -> Res<()> {
    let o = options(cx, rt, arg)?;
    let refuse = |cx: &Cx, rt: &mut Runtime, why: &str| Err(dom_err(cx, rt, "NotAllowedError", why));
    let (framed, pip, leaving) = {
        let page = cx.page.borrow();
        (page.frame.depth > 0, page.pip_window, page.leaving.is_some())
    };
    if framed || sillar_webapi_core::blank::is_discarded(cx) {
        return refuse(cx, rt, "Opening a PiP window is only allowed from a top-level browsing context.");
    }
    if pip {
        return refuse(cx, rt, "Opening a PiP window from a PiP window is not allowed.");
    }
    if !sillar_webapi_core::page::transient_activation(cx) {
        return refuse(cx, rt, "Document PiP requires user activation.");
    }
    if (o.width == 0) != (o.height == 0) {
        return Err(cx.range_error(rt, "Both width and height must be specified, or neither of them."));
    }
    sillar_webapi_core::page::consume_activation(cx);
    // La que hubiera, o la que aun se esperaba, se cierra.
    let (waiting, last) = with(cx, |s| (s.picture.pending.take(), s.picture.last.take()));
    if let Some((key, _, old)) = waiting {
        let e = dom_err(cx, rt, "AbortError", "Another PiP window was requested.");
        let old = old.get(rt);
        rt.reject_promise_with(old, e).map_err(|e| cx.jerr(e))?;
        windows::close_remote(cx, &WindowRef::Popup(key));
    }
    if let Some((key, _)) = last {
        windows::close_remote(cx, &WindowRef::Popup(key));
    }
    if leaving || !popup::may_defer(cx) {
        return refuse(cx, rt, "This document cannot open a PiP window.");
    }
    let Some(key) = windows::reserve(cx) else {
        return refuse(cx, rt, "Too many windows opened by this one are still open.");
    };
    let size = |v: u64| u32::try_from(v).ok().filter(|v| *v > 0).or_else(|| (v > 0).then_some(u32::MAX));
    let features = PopupFeatures { width: size(o.width), height: size(o.height), left: None, top: None, picture: Some(o.no_return) };
    cx.host().window_op(WindowOp::Open {
        key,
        url: String::new(),
        name: String::new(),
        features: Some(features),
        noopener: false,
        noreferrer: false,
        user_gesture: true,
    });
    popup::defer_picture(cx, key);
    let view = crate::frames::remote(cx, rt, WindowRef::Popup(key))?;
    let window = rt.root(view);
    if !popup::wake(cx, rt, &WindowRef::Popup(key), view) {
        windows::close_remote(cx, &WindowRef::Popup(key));
        return refuse(cx, rt, "The PiP window could not be created.");
    }
    let held = rt.root(promise);
    with(cx, |s| s.picture.pending = Some((key, window, held)));
    Ok(())
}

/// Lo que contesta el navegador a una peticion.
#[doc(hidden)] // para sillar-webapi
pub fn state(cx: &Cx, rt: &mut Runtime, s: &WindowState) -> Res<()> {
    let (key, opened) = match s {
        WindowState::Pictured(WindowRef::Popup(k)) => (*k, true),
        WindowState::Closed(WindowRef::Popup(k)) => (*k, false),
        _ => return Ok(()),
    };
    let Some((_, window, promise)) = with(cx, |s| s.picture.pending.take_if(|p| p.0 == key)) else { return Ok(()) };
    let promise = promise.get(rt);
    if !opened {
        let e = dom_err(cx, rt, "NotAllowedError", "The PiP window was not opened.");
        return rt.reject_promise_with(promise, e).map_err(|e| cx.jerr(e));
    }
    let value = window.get(rt);
    let held = rt.root(value);
    with(cx, |s| s.picture.last = Some((key, held)));
    // Primero sigue quien esperaba la promesa; el suceso es una tarea.
    rt.fulfill_promise(promise, value).map_err(|e| cx.jerr(e))?;
    sillar_webapi_core::eventloop::queue_task(
        cx,
        Box::new(move |cx, rt| {
            let target = manager(cx, rt)?;
            let (ev, data) = events::new_trusted_event(cx, rt, "DocumentPictureInPictureEvent", "enter", false, false)?;
            let window = window.get(rt);
            cx.slot_set(rt, ev, "window", window)?;
            let to = events::target_of(cx, rt, target)?;
            events::dispatch(cx, rt, to, target, ev, data).map(|_| ())
        }),
    );
    Ok(())
}
