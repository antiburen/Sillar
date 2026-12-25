//! `CloseWatcher` (HTML): lo que un script abre para que Escape lo cierre, en la misma pila que
//! los dialogos y los popovers `auto` ([`crate::closewatch`]).

use crate::closewatch::{self, Watch};
use rsm_js::{CallInfo, HostResult, Runtime, Value};
use rsm_webapi_core::bind::{Cls, Reg, dict_get};
use rsm_webapi_core::cx::{Cx, Res};
use rsm_webapi_core::eventloop::{self, Algo};
use rsm_webapi_core::events;
use rsm_webapi_core::exc::dom_err;
use rsm_webapi_core::obj::ObjData;
use std::rc::Rc;

/// Lo que guarda el objeto: esta activo mientras la pila tenga su numero.
struct Handle(u32);

const PREFIX: &str = "Failed to construct 'CloseWatcher': ";

/// Un documento que ya no esta activo no crea watchers ni cierra los que tuviera.
fn gone(cx: &Cx) -> bool {
    cx.dead.get() || rsm_webapi_core::blank::is_retired(cx)
}

fn construct(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    if gone(cx) {
        return Err(dom_err(cx, rt, "InvalidStateError", &format!("{PREFIX}CloseWatchers cannot be created in detached Windows.")));
    }
    let options = call.arg(0);
    let mut signal = None;
    if !options.is_nullish() {
        if !options.is_object() {
            return Err(cx.type_error(rt, &format!("{PREFIX}The provided value is not of type 'CloseWatcherOptions'.")));
        }
        let v = dict_get(cx, rt, options, "signal")?;
        if !v.is_undefined() {
            if !eventloop::is_signal(cx, rt, v) {
                let message = format!("{PREFIX}Failed to read the 'signal' property from 'CloseWatcherOptions': Failed to convert value to 'AbortSignal'.");
                return Err(cx.type_error(rt, &message));
            }
            // Crear el objeto puede correr codigo de la pagina: la senal, sujeta.
            signal = Some(rt.root(v));
        }
    }
    let id = closewatch::new_script(cx, rt)?;
    let watcher = cx.new_obj_for(rt, call, cx.c().get("CloseWatcher"), ObjData::area_new(Handle(id)))?;
    let signal = signal.map(|s| s.get(rt));
    // Con la senal ya abortada nace destruido.
    if signal.is_some_and(|s| eventloop::signal_aborted(cx, rt, s)) {
        return Ok(watcher);
    }
    closewatch::add_script(cx, rt, id, watcher)?;
    if let Some(s) = signal {
        eventloop::add_algo(cx, rt, s, Algo::Callback(Box::new(move |cx, rt| closewatch::remove(cx, rt, Watch::Script(id)))));
    }
    Ok(watcher)
}

fn this_watcher(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<u32> {
    let id = cx.obj_data(rt, v).and_then(|d| cx.s.borrow().objs.get(d).and_then(|o| o.area::<Handle>()).map(|h| h.0));
    id.ok_or_else(|| cx.type_error(rt, "Illegal invocation"))
}

/// «Pedir que se cierre»: `cancel`, que puede impedirlo, y si no [`close`]. Falso si lo impidio.
pub(crate) fn request_close(cx: &Cx, rt: &mut Runtime, id: u32, by_user: bool) -> Res<bool> {
    let Some(watcher) = (if gone(cx) { None } else { closewatch::script(cx, rt, id)? }) else { return Ok(true) };
    let watcher = rt.root(watcher);
    let go = closewatch::cancel(cx, rt, Watch::Script(id), by_user, |rt, can| {
        let v = watcher.get(rt);
        events::fire_at(cx, rt, v, "cancel", false, can)
    })?;
    if go {
        close(cx, rt, id)?;
    }
    Ok(go)
}

/// Lo destruye y, si seguia activo, lanza `close`.
fn close(cx: &Cx, rt: &mut Runtime, id: u32) -> Res<()> {
    let Some(watcher) = (if gone(cx) { None } else { closewatch::script(cx, rt, id)? }) else { return Ok(()) };
    let watcher = rt.root(watcher);
    closewatch::remove(cx, rt, Watch::Script(id))?;
    let v = watcher.get(rt);
    events::fire_at(cx, rt, v, "close", false, false)?;
    Ok(())
}

pub(crate) fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    let class = Cls::new(cx, "CloseWatcher").parent(reg.get("EventTarget")).ctor(construct);
    events::handler_props(class, &["cancel", "close"])
        .method("close", 0, |cx, rt, call| {
            let id = this_watcher(cx, rt, call.this)?;
            close(cx, rt, id)?;
            Ok(Value::UNDEFINED)
        })
        .method("destroy", 0, |cx, rt, call| {
            let id = this_watcher(cx, rt, call.this)?;
            closewatch::remove(cx, rt, Watch::Script(id))?;
            Ok(Value::UNDEFINED)
        })
        .method("requestClose", 0, |cx, rt, call| {
            let id = this_watcher(cx, rt, call.this)?;
            request_close(cx, rt, id, false)?;
            Ok(Value::UNDEFINED)
        })
        .obj(rt, reg);
    Ok(())
}
