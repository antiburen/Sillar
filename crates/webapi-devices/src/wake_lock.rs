//! Las primitivas de `wake_lock.js` y `navigator.wakeLock`.

use crate::{Lazy, Native, brand_navigator, dispatch_on, load, send, trusted};
use sillar_js::{CallInfo, Runtime, Value};
use sillar_webapi_core::bind::{call, get};
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_host::devices::{DeviceOp, Policy};
use std::rc::Rc;

const WAKE_LOCK: Lazy = Lazy {
    names: &["WakeLock", "WakeLockSentinel"],
    misc: "wakeLockApi",
    script: include_str!("wake_lock.js"),
    url: "sillar:wake-lock",
    natives: &[
        ("held", 1, held as Native),
        ("visible", 0, visible),
        ("allowed", 0, allowed),
        ("detached", 0, detached),
        ("trusted", 1, trusted),
        ("fire", 2, fire),
    ],
};

/// Solo en contextos seguros, como en Chrome.
pub(crate) fn install(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    if !sillar_webapi_core::page::secure_context(cx) {
        return Ok(());
    }
    WAKE_LOCK.install(cx, rt)?;
    let c = cx.clone();
    rt.when_built(cx.c().get("Navigator"), move |rt, _, proto| {
        let c = c.clone();
        // En un prototipo recien hecho no puede fallar.
        let _ = rt.define_getter(proto, "wakeLock", move |rt, call| {
            brand_navigator(&c, rt, call.this)?;
            let api = load(&c, rt, &WAKE_LOCK)?;
            get(&c, rt, api, "wakeLock")
        });
    });
    Ok(())
}

/// El documento se oculta: lo que sujetaba se suelta, con su suceso `release`.
pub(crate) fn release_all(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let api = cx.misc(rt, WAKE_LOCK.misc);
    if api.is_undefined() {
        return Ok(());
    }
    let f = get(cx, rt, api, "releaseAll")?;
    call(cx, rt, f, Value::UNDEFINED, &[])?;
    Ok(())
}

fn held(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let held = rt.to_boolean(call.arg(0));
    send(cx, DeviceOp::WakeLock { held });
    Ok(Value::UNDEFINED)
}

fn visible(cx: &Rc<Cx>, _: &mut Runtime, _: &CallInfo) -> Res<Value> {
    Ok(Value::boolean(!cx.page.borrow().hidden))
}

fn allowed(cx: &Rc<Cx>, _: &mut Runtime, _: &CallInfo) -> Res<Value> {
    Ok(Value::boolean(cx.with_host(|h, _| h.device_allowed(Policy::ScreenWakeLock))))
}

/// El marco del documento se quito, o es un documento en blanco sin canal con el navegador.
fn detached(cx: &Rc<Cx>, _: &mut Runtime, _: &CallInfo) -> Res<Value> {
    Ok(Value::boolean(cx.dead.get() || sillar_webapi_core::blank::is_retired(cx) || sillar_webapi_core::blank::is_blank_frame(cx)))
}

fn fire(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    dispatch_on(cx, rt, call.arg(0), call.arg(1))
}
