//! Workers dedicados: `Worker` en la ventana y `DedicatedWorkerGlobalScope` en el worker.
//!
//! Cada worker tiene su propio `Runtime` en su propio hilo, con su bucle de eventos, su heap
//! y su presupuesto de tiempo por tarea. Por dentro es una `Window` en modo worker:
//! las mismas clases que la ventana, con el global cambiado a `DedicatedWorkerGlobalScope` y
//! sin nada que dependa del documento (el documento interno existe, pero ningun script puede
//! alcanzarlo). Asi `fetch`, XHR, temporizadores, `Blob`, `URL`, `TextEncoder`, `crypto`,
//! `performance` y los eventos son exactamente los de la ventana.
//!
//! - Red: el `Host` del worker no tiene red propia. Cada peticion sube a la ventana que lo creo,
//!   que la hace con su `Host` como una mas de la pagina (el mismo intermediario, las mismas
//!   politicas) y le reenvia la respuesta. Al terminar el worker se abortan las suyas.
//! - Mensajes: se serializan a una lista de [`Item`]s que no depende del runtime y se
//!   reconstruyen en el otro hilo. Los `ArrayBuffer` transferidos se mueven sin copiarse.
//! - `terminate()` marca el cierre e interrumpe el runtime desde fuera: corta tambien un bucle
//!   infinito o una espera de `importScripts`.
//! - Sin tope de tiempo por tarea (como Chrome): un worker puede calcular minutos sin bloquear la
//!   pagina.
//! - Limites por pagina: [`MAX_WORKERS`] vivos, [`WORKER_HEAP_BYTES`] de heap cada uno y
//!   [`WORKERS_TOTAL_HEAP_BYTES`] entre todos, contados segun se usan (ver [`Pool`]); colas de
//!   mensajes acotadas en bytes.
//!
//! - `SharedWorker` ([`shared`]): los guarda el navegador; los de service workers, en [`service`].
//!
//! No soportado: workers anidados (`Worker` no existe dentro de un worker), `SharedWorker` desde
//! `blob:` y `data:`, `requestAnimationFrame` en workers y CSP propia del worker (hereda la de la
//! pagina).
//!
//! El estado, lo que viaja entre hilos y los `AudioWorklet` son del nucleo (`sillar_webapi_core::worker`).

use crate::bind::*;
use crate::cx::{Cx, Res, UNDEF};
use crate::exc::dom_err;
use crate::host::{ConsoleLevel, Destination, FetchRequest, Host, Priority, RequestId, ResponseHead, ThreadServices};
use crate::obj::ObjData;
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_sys::wait;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

pub(crate) use sillar_webapi_core::worker::*;

mod service;
pub use service::{SERVICE_WORKER_ID, shared_connect, start_service_worker, start_shared_worker, sw_ports_arrive, sw_to_worker};
mod shared;
pub use shared::fire_connect;

/// Mensajes del worker que la ventana atiende por tarea.
const PUMP_BATCH: usize = 64;

// ---- lado de la ventana ----

fn parse_options(cx: &Cx, rt: &mut Runtime, o: Value, iface: &str) -> Res<(bool, String, String)> {
    let ty = dict_str(cx, rt, o, "type")?.unwrap_or_else(|| "classic".into());
    let module = match ty.as_str() {
        "classic" => false,
        "module" => true,
        _ => return Err(cx.type_error(rt, &format!("Failed to construct '{iface}': Failed to read the 'type' property from 'WorkerOptions': The provided value '{ty}' is not a valid enum value of type WorkerType."))),
    };
    let name = dict_str(cx, rt, o, "name")?.unwrap_or_default();
    let cred = dict_str(cx, rt, o, "credentials")?.unwrap_or_else(|| "same-origin".into());
    if !matches!(cred.as_str(), "omit" | "same-origin" | "include") {
        return Err(
            cx.type_error(rt, &format!("Failed to construct '{iface}': The provided value '{cred}' is not a valid enum value of type RequestCredentials."))
        );
    }
    Ok((module, name, cred))
}

fn worker_ctor(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    need(cx, rt, call, 1, "Worker")?;
    let spec = crate::csp::trusted_text(cx, rt, call.arg(0), crate::csp::Trusted::ScriptUrl, "Worker constructor")?;
    let (module, name, credentials) = parse_options(cx, rt, call.arg(1), "Worker")?;
    let Some(url) = crate::page::resolve(cx, &spec) else {
        return Err(dom_err(cx, rt, "SyntaxError", &format!("Failed to construct 'Worker': The URL '{spec}' is invalid.")));
    };
    let doc = crate::page::policy_url(cx);
    let origin = cx.page.borrow().origin();
    let allowed = match url.scheme() {
        // Las `blob:` se buscan entre las de esta misma ventana.
        "data" | "blob" => true,
        _ => url.origin().same_origin(&origin),
    };
    if !allowed {
        return Err(dom_err(
            cx,
            rt,
            "SecurityError",
            &format!("Failed to construct 'Worker': Script at '{}' cannot be accessed from origin '{}'.", url.as_str(), origin.serialize()),
        ));
    }
    let mark = crate::csp::mark(cx);
    let allowed = crate::csp::check(cx, "worker-src", url.as_str(), |p| p.allows_worker(&url, &doc));
    crate::csp::locate(cx, rt, mark);
    if !allowed {
        return Err(dom_err(
            cx,
            rt,
            "SecurityError",
            &format!("Failed to construct 'Worker': Access to the script at '{}' is denied by the document's Content Security Policy.", url.as_str()),
        ));
    }
    // Un documento en blanco no tiene hilos propios: los de la ventana en la que esta.
    let top = crate::blank::root(cx);
    let services = cx.host().thread_services().or_else(|| {
        let lent = crate::blank::is_blank_frame(cx) && !crate::blank::is_retired(cx);
        lent.then(|| top.host().thread_services()).flatten()
    });
    let Some(services) = services else {
        return Err(dom_err(cx, rt, "NotSupportedError", "Failed to construct 'Worker': Workers are not available in this context."));
    };
    let class = cx.c().get("Worker");
    let obj = cx.new_obj_for(rt, call, class, ObjData::Plain)?;
    // Fuente local: se lee aqui, con los `blob:` de la ventana.
    let source = if matches!(url.scheme(), "data" | "blob") {
        match crate::net::local_response(cx, rt, &url)? {
            Some((bytes, _)) => Some(bytes),
            None => {
                queue_error_event(cx, rt, obj)?;
                return Ok(obj);
            }
        }
    } else {
        None
    };
    let mut slot = cx.wk.parent.borrow_mut();
    let p = slot.get_or_insert_with(|| new_parent(cx, services.clone()));
    // Limites de la pagina.
    if p.budget.live.load(Ordering::SeqCst) >= MAX_WORKERS || !p.budget.pool.has_room(WORKER_START_BYTES) {
        drop(slot);
        cx.console(ConsoleLevel::Error, &format!("The worker '{}' was not started: the page has too many workers.", url.as_str()));
        queue_error_event(cx, rt, obj)?;
        return Ok(obj);
    }
    let id = next_worker(cx);
    let (dtx, drx) = wait::channel();
    let shared = Arc::new(Shared::starting());
    // Como en quien lo crea, pero el de un marco en blanco no decodifica.
    let video = cx.host().video_codecs().then(|| !crate::blank::is_blank_frame(cx));
    let page = cx.page.borrow();
    let init = Init {
        id,
        url: url.as_str().to_string(),
        name,
        module,
        credentials,
        languages: page.languages.clone(),
        time_origin: page.time_origin,
        started: Instant::now(),
        // Un worker `data:` (origen opaco) nunca esta aislado (HTML, "run a worker").
        cross_origin_isolated: page.cross_origin_isolated && url.scheme() != "data",
        data_blocked: page.data_blocked,
        time_zone: top.wk.time_zone.borrow().clone(),
        zone: top.wk.zone.borrow().clone(),
        // HTML, "run a worker": el de un worker `data:` es opaco, sea cual sea el de quien lo crea.
        origin: match url.scheme() {
            "data" => Some("null".to_string()),
            _ => page.frame.origin.as_ref().map(|o| o.serialize()),
        },
        csp: page.scripts.policies.clone(),
        source,
        service: None,
        shared_worker: false,
        worklet: None,
        up: p.tx.clone(),
        down: drx,
        wake: dtx.clone(),
        shared: shared.clone(),
        budget: p.budget.clone(),
        on_screen: cx.wk.child.borrow().as_ref().map_or_else(|| top.wk.on_screen.clone(), |c| c.on_screen.clone()),
        pending: p.pending.clone(),
        services: p.services.clone(),
        canvas_budget: cx.cv.budget(),
        canvas_noise: !cx.cv.no_noise.get(),
        video,
        budget_clock: rt.budget_clock(),
    };
    drop(page);
    let now = cx.host().now();
    let init = Init { time_origin: init.time_origin + now, started: Instant::now(), ..init };
    p.budget.live.fetch_add(1, Ordering::SeqCst);
    let budget = p.budget.clone();
    let spawned =
        std::thread::Builder::new().name("sillar-worker".into()).stack_size(WORKER_STACK_BYTES).spawn(move || (crate::areas::areas().worker_main)(init));
    if spawned.is_err() {
        budget.live.fetch_sub(1, Ordering::SeqCst);
        drop(slot);
        cx.console(ConsoleLevel::Error, "The worker could not be started.");
        queue_error_event(cx, rt, obj)?;
        return Ok(obj);
    }
    let root = rt.root(obj);
    let data = cx.obj_data(rt, obj).unwrap_or(0);
    p.workers.insert(id, Handle { down: dtx, shared, obj: Some(root), val: obj, data });
    drop(slot);
    cx.slot_set(rt, obj, "wid", Value::number(id as f64))?;
    Ok(obj)
}

fn queue_error_event(cx: &Cx, rt: &mut Runtime, obj: Value) -> Res<()> {
    let r = rt.root(obj);
    crate::eventloop::queue_task(
        cx,
        Box::new(move |cx, rt| {
            let o = r.get(rt);
            crate::events::fire_at(cx, rt, o, "error", false, true)?;
            Ok(())
        }),
    );
    Ok(())
}

fn worker_id(cx: &Cx, rt: &mut Runtime, this: Value) -> Res<u32> {
    let class = cx.c().get("Worker");
    if !matches!(rt.host_data(this), Some((c, _)) if c == class) {
        return Err(cx.type_error(rt, "Illegal invocation"));
    }
    Ok(cx.slot_get(rt, this, "wid")?.as_number().unwrap_or(0.0) as u32)
}

/// Lee la lista de transferencia de `postMessage(msg, transfer)` o `postMessage(msg, { transfer })`.
fn transfer_arg(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<Value> {
    if v.is_object() && !rt.is_array_value(v) {
        let has_iter = {
            let f = cx.misc(rt, "hasIterator");
            call(cx, rt, f, Value::UNDEFINED, &[v])? == Value::TRUE
        };
        if !has_iter {
            return dict_get(cx, rt, v, "transfer");
        }
    }
    Ok(v)
}

fn worker_post(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let id = worker_id(cx, rt, call.this)?;
    need(cx, rt, call, 1, "postMessage")?;
    let transfer = transfer_arg(cx, rt, call.arg(1))?;
    let items = serialize(cx, rt, call.arg(0), transfer)?;
    let p = cx.wk.parent.borrow();
    let Some(h) = p.as_ref().and_then(|p| p.workers.get(&id)) else { return UNDEF };
    if h.shared.closing.load(Ordering::SeqCst) {
        return UNDEF;
    }
    // Sin tope, como los navegadores: lo que espera al worker es memoria de este proceso, y el que
    // se pasa se cierra a la vista. Bloquear aqui podria no acabar (el worker puede estar
    // esperando a la ventana).
    let ids: Vec<(u64, u64)> = port_ids(&items);
    let _ = h.down.send(Down::Message(items));
    drop(p);
    if !ids.is_empty()
        && let Some(p) = cx.wk.parent.borrow_mut().as_mut()
    {
        for (pid, peer) in ids {
            p.owners.insert(pid, id);
            p.owners.entry(peer).or_insert(0);
        }
    }
    UNDEF
}

fn worker_terminate(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let id = worker_id(cx, rt, call.this)?;
    terminate(cx, id);
    UNDEF
}

/// Hilos de workers aun vivos.
#[doc(hidden)] // interno de sillar-webapi
pub fn live_threads(cx: &Cx) -> usize {
    cx.wk.parent.borrow().as_ref().map_or(0, |p| p.budget.live.load(Ordering::SeqCst))
}

/// Vueltas que han dado los bucles de los worklets de esta ventana.
#[doc(hidden)] // interno de sillar-webapi
pub fn worklet_turns(cx: &Cx) -> usize {
    cx.wk.parent.borrow().as_ref().map_or(0, |p| p.workers.values().map(|h| h.shared.turns.load(Ordering::SeqCst)).sum())
}

/// Hay mensajes de algun worker sin atender.
#[doc(hidden)] // interno de sillar-webapi
pub fn has_pending(cx: &Cx) -> bool {
    cx.wk.parent.borrow().as_ref().is_some_and(|p| p.pending.load(Ordering::SeqCst) > 0)
}

/// Algun worker suyo aun tiene trabajo, o mandado algo sin atender.
#[doc(hidden)] // interno de sillar-webapi
pub fn busy(cx: &Cx) -> bool {
    has_pending(cx) || cx.wk.parent.borrow().as_ref().is_some_and(|p| p.workers.values().any(|h| h.shared.busy.load(Ordering::SeqCst)))
}

/// Atiende lo que mandaron los workers: peticiones de red al momento; mensajes, errores y
/// consola como tareas. Devuelve si habia algo.
#[doc(hidden)] // interno de sillar-webapi
pub fn pump(cx: &Cx) -> bool {
    let mut did = false;
    for _ in 0..PUMP_BATCH {
        let next = {
            let slot = cx.wk.parent.borrow();
            let Some(p) = slot.as_ref() else { return did };
            match p.rx.try_recv() {
                Ok(m) => {
                    p.pending.fetch_sub(1, Ordering::SeqCst);
                    m
                }
                Err(_) => return did,
            }
        };
        did = true;
        let (id, m) = next;
        match m {
            Up::Fetch(wid, req) => {
                let alive = cx.wk.parent.borrow().as_ref().and_then(|p| p.workers.get(&id)).is_some_and(|h| !h.shared.closing.load(Ordering::SeqCst));
                let dest = req.destination;
                let rid = if alive { cx.host().fetch_from_worker((*req).into(), id) } else { None };
                let mut slot = cx.wk.parent.borrow_mut();
                let Some(p) = slot.as_mut() else { continue };
                match rid {
                    Some(r) => {
                        p.routes.insert(r, (id, wid, dest));
                    }
                    None => {
                        if let Some(h) = p.workers.get(&id) {
                            let _ = h.down.send(Down::Done(wid, false));
                        }
                    }
                }
            }
            Up::NetRead(wid, bytes) => {
                let rid = cx.wk.parent.borrow().as_ref().and_then(|p| p.routes.iter().find(|(_, v)| (v.0, v.1) == (id, wid)).map(|(k, _)| *k));
                if let Some(r) = rid {
                    cx.host().net_read(r, bytes);
                }
            }
            Up::Abort(wid) => {
                let rid = {
                    let mut slot = cx.wk.parent.borrow_mut();
                    let Some(p) = slot.as_mut() else { continue };
                    let r = p.routes.iter().find(|(_, v)| (v.0, v.1) == (id, wid)).map(|(k, _)| *k);
                    if let Some(r) = r {
                        p.routes.remove(&r);
                    }
                    r
                };
                if let Some(r) = rid {
                    cx.host().abort_fetch(r);
                }
            }
            Up::WsOpen(wid, req) => {
                let alive = cx.wk.parent.borrow().as_ref().and_then(|p| p.workers.get(&id)).is_some_and(|h| !h.shared.closing.load(Ordering::SeqCst));
                let sid = if alive { cx.host().ws_open(crate::host::WsOpen { worker: id, ..req }) } else { None };
                let mut slot = cx.wk.parent.borrow_mut();
                let Some(p) = slot.as_mut() else { continue };
                match sid {
                    Some(s) => {
                        p.ws_routes.insert(s, (id, wid));
                    }
                    None => {
                        if let Some(h) = p.workers.get(&id) {
                            let _ = h.down.send(Down::Ws(wid, crate::host::WsNotice::Error));
                            let _ = h.down.send(Down::Ws(wid, crate::host::WsNotice::Closed { code: 1006, reason: String::new(), clean: false }));
                        }
                    }
                }
            }
            Up::WsSend(wid, data) => {
                let sid = cx.wk.parent.borrow().as_ref().and_then(|p| p.ws_routes.iter().find(|(_, v)| **v == (id, wid)).map(|(k, _)| *k));
                if let Some(s) = sid {
                    cx.host().ws_send(s, data);
                }
            }
            Up::WsClose(wid, code, reason) => {
                let sid = cx.wk.parent.borrow().as_ref().and_then(|p| p.ws_routes.iter().find(|(_, v)| **v == (id, wid)).map(|(k, _)| *k));
                if let Some(s) = sid {
                    cx.host().ws_close(s, code, &reason);
                }
            }
            Up::WsAbort(wid) => {
                let sid = {
                    let mut slot = cx.wk.parent.borrow_mut();
                    let Some(p) = slot.as_mut() else { continue };
                    let s = p.ws_routes.iter().find(|(_, v)| **v == (id, wid)).map(|(k, _)| *k);
                    if let Some(s) = s {
                        p.ws_routes.remove(&s);
                    }
                    s
                };
                if let Some(s) = sid {
                    cx.host().ws_abort(s);
                }
            }
            Up::Console(level, msg, src, line) => cx.host().console(level, &msg, &src, line),
            Up::RefusedImport(url, from) => {
                if let Ok(u) = sillar_url::Url::parse(&url) {
                    crate::csp::report_worker_import(cx, &u, from.as_deref());
                }
            }
            Up::Idb(data) => {
                let alive = match cx.wk.parent.borrow_mut().as_mut() {
                    Some(p) if p.workers.get(&id).is_some_and(|h| !h.shared.closing.load(Ordering::SeqCst)) => {
                        p.idb_users.insert(id);
                        true
                    }
                    _ => false,
                };
                if alive {
                    cx.host().idb_send(id, data);
                }
            }
            Up::Exported(ports) => moved_out(cx, id, &ports),
            Up::Sw(data) => {
                let alive = cx.wk.parent.borrow().as_ref().and_then(|p| p.workers.get(&id)).is_some_and(|h| !h.shared.closing.load(Ordering::SeqCst));
                if alive {
                    cx.host().sw_send(id, data);
                }
            }
            Up::Cache(data) => {
                let alive = cx.wk.parent.borrow().as_ref().and_then(|p| p.workers.get(&id)).is_some_and(|h| !h.shared.closing.load(Ordering::SeqCst));
                if alive {
                    (crate::areas::areas().cache_relay)(cx, id, data);
                }
            }
            Up::Codec(local, op, size) => codec::from_worker(cx, id, local, *op, size),
            Up::Coord(op) => {
                let alive = cx.wk.parent.borrow().as_ref().and_then(|p| p.workers.get(&id)).is_some_and(|h| !h.shared.closing.load(Ordering::SeqCst));
                if alive && op != crate::host::CoordOp::Gone {
                    cx.host().coord_send(id, op);
                }
            }
            Up::Audio(msg) => (crate::areas::areas().audio_up)(cx, id, Some(msg)),
            Up::WorkletPort(target, items, size, charge) => {
                if let Some(h) = cx.wk.parent.borrow().as_ref().and_then(|p| p.workers.get(&id)) {
                    h.shared.up_bytes.fetch_sub(size, Ordering::SeqCst);
                    h.shared.up_count.fetch_sub(1, Ordering::SeqCst);
                }
                drop(charge);
                route_port(cx, id, target, items);
            }
            Up::Port(target, items, size) => {
                if let Some(h) = cx.wk.parent.borrow().as_ref().and_then(|p| p.workers.get(&id)) {
                    h.shared.up_bytes.fetch_sub(size, Ordering::SeqCst);
                    h.shared.up_count.fetch_sub(1, Ordering::SeqCst);
                }
                route_port(cx, id, target, items);
            }
            Up::Message(items, size) => {
                if let Some(p) = cx.wk.parent.borrow_mut().as_mut() {
                    if let Some(h) = p.workers.get(&id) {
                        h.shared.up_bytes.fetch_sub(size, Ordering::SeqCst);
                        h.shared.up_count.fetch_sub(1, Ordering::SeqCst);
                    }
                    for (pid, peer) in port_ids(&items) {
                        p.owners.insert(pid, 0);
                        p.owners.entry(peer).or_insert(id);
                    }
                }
                let cell = RefCell::new(Some(items));
                crate::eventloop::queue_task(
                    cx,
                    Box::new(move |cx, rt| {
                        let Some(obj) = live_object(cx, rt, id) else { return Ok(()) };
                        let items = cell.borrow_mut().take().unwrap_or_default();
                        match deserialize_ports(cx, rt, items) {
                            Ok((v, ports)) => crate::eventloop::deliver_message_ports(cx, rt, obj, v, "", Value::NULL, &ports),
                            Err(e) if cx.is_term(e) => Err(e),
                            Err(_) => {
                                crate::events::fire_at(cx, rt, obj, "messageerror", false, false)?;
                                Ok(())
                            }
                        }
                    }),
                );
            }
            Up::Error(msg, src, line, col) => crate::eventloop::queue_task(
                cx,
                Box::new(move |cx, rt| {
                    let Some(obj) = live_object(cx, rt, id) else { return Ok(()) };
                    let (ev, d) = crate::events::new_trusted_event(cx, rt, "ErrorEvent", "error", false, true)?;
                    crate::events::with_event(cx, d, |e| {
                        e.set_str("message", Some(msg.as_str().into()));
                        e.set_str("filename", Some(src.as_str().into()));
                        e.set_num("lineno", line as f64);
                        e.set_num("colno", col as f64);
                    });
                    cx.slot_set(rt, ev, "error", Value::NULL)?;
                    let t = crate::events::target_of(cx, rt, obj)?;
                    if crate::events::dispatch(cx, rt, t, obj, ev, d)? {
                        cx.host().console(ConsoleLevel::Error, &msg, &src, line);
                    }
                    Ok(())
                }),
            ),
            Up::LoadError(msg) => {
                cx.console(ConsoleLevel::Error, &msg);
                if cx.wk.parent.borrow().as_ref().is_some_and(|p| p.shared_thread == Some(id)) {
                    cx.host().shared_worker_closed(true);
                }
                crate::eventloop::queue_task(
                    cx,
                    Box::new(move |cx, rt| {
                        let Some(obj) = live_object(cx, rt, id) else { return Ok(()) };
                        crate::events::fire_at(cx, rt, obj, "error", false, true)?;
                        Ok(())
                    }),
                );
            }
            Up::Media(m, size) => {
                if let Some(h) = cx.wk.parent.borrow().as_ref().and_then(|p| p.workers.get(&id)) {
                    h.shared.up_bytes.fetch_sub(size, Ordering::SeqCst);
                    h.shared.up_count.fetch_sub(1, Ordering::SeqCst);
                }
                (crate::areas::areas().media_up)(cx, id, *m);
            }
            Up::Exited => {
                (crate::areas::areas().media_gone)(cx, id);
                (crate::areas::areas().audio_up)(cx, id, None);
                let mut gone = None;
                let aborts = {
                    let mut slot = cx.wk.parent.borrow_mut();
                    let Some(p) = slot.as_mut() else { continue };
                    let aborts: Vec<RequestId> = p.routes.iter().filter(|(_, r)| r.0 == id).map(|(k, _)| *k).collect();
                    for a in &aborts {
                        p.routes.remove(a);
                    }
                    p.owners.retain(|_, o| *o != id);
                    let socks: Vec<crate::host::WsId> = p.ws_routes.iter().filter(|(_, r)| r.0 == id).map(|(k, _)| *k).collect();
                    for s in &socks {
                        p.ws_routes.remove(s);
                    }
                    if p.idb_users.remove(&id) {
                        let mut b = Vec::new();
                        sillar_idb::tlv::frame(&sillar_idb::Item::List(vec![sillar_idb::Item::Num(f64::from(sillar_idb::engine::op::GONE))]), &mut b);
                        gone = Some(b);
                    }
                    (aborts, socks)
                };
                if let Some(b) = gone.take() {
                    cx.host().idb_send(id, b);
                }
                (crate::areas::areas().cache_relay_gone)(cx, id);
                codec::gone(cx, id);
                if cx.wk.parent.borrow().as_ref().is_some_and(|p| p.service == Some(id)) {
                    (crate::areas::areas().service_exited)(cx, id);
                }
                if cx.wk.parent.borrow().as_ref().is_some_and(|p| p.shared_thread == Some(id)) {
                    cx.host().shared_worker_closed(false);
                }
                // Siempre: el navegador lo tiene por cliente aunque no usara nada de esto.
                cx.host().coord_send(id, crate::host::CoordOp::Gone);
                for a in aborts.0 {
                    cx.host().abort_fetch(a);
                }
                for s in aborts.1 {
                    cx.host().ws_abort(s);
                }
                // El objeto se suelta en una tarea: los eventos ya encolados aun lo encuentran.
                crate::eventloop::queue_task(
                    cx,
                    Box::new(move |cx, _| {
                        let h = cx.wk.parent.borrow_mut().as_mut().and_then(|p| p.workers.remove(&id));
                        drop(h);
                        Ok(())
                    }),
                );
            }
        }
    }
    did
}

fn live_object(cx: &Cx, rt: &Runtime, id: u32) -> Option<Value> {
    let slot = cx.wk.parent.borrow();
    let h = slot.as_ref()?.workers.get(&id)?;
    if let Some(r) = &h.obj {
        return Some(r.get(rt));
    }
    // Sin raiz: vale si sigue siendo el mismo objeto.
    (!h.shared.closing.load(Ordering::SeqCst) && rt.weak_host_data(h.val).is_some_and(|x| x.1 == h.data)).then_some(h.val)
}

/// Tras cada tarea: el objeto `Worker` con oyentes se mantiene vivo; sin ellos, solo mientras
/// el script lo alcance (su worker sigue de todos modos).
#[doc(hidden)] // interno de sillar-webapi
pub fn retain(cx: &Cx, rt: &mut Runtime) {
    let mut slot = cx.wk.parent.borrow_mut();
    let Some(p) = slot.as_mut() else { return };
    let s = cx.s.borrow();
    for h in p.workers.values_mut() {
        if h.shared.closing.load(Ordering::SeqCst) {
            continue;
        }
        let listening = s.listeners.get(&h.data).is_some_and(|l| !l.is_empty());
        if listening && h.obj.is_none() {
            if rt.weak_host_data(h.val).is_some_and(|x| x.1 == h.data) {
                h.obj = Some(rt.root(h.val));
            }
        } else if !listening && h.obj.is_some() {
            h.obj = None;
        }
    }
}

/// El navegador no pudo conectar el `SharedWorker` `id`, o su script fallo.
#[doc(hidden)] // interno de sillar-webapi
pub fn shared_worker_error(cx: &Cx, id: u32, message: &str) {
    shared::error(cx, id, &format!("SharedWorker: {message}"));
}

/// El documento tiene algun `SharedWorker`: no puede ir a la cache de ida y vuelta.
#[doc(hidden)] // interno de sillar-webapi
pub fn shared_connected(cx: &Cx) -> bool {
    !cx.wk.clients.borrow().is_empty()
}

/// Respuestas de IndexedDB para el worker `id`.
#[doc(hidden)] // interno de sillar-webapi
pub fn idb_to_worker(cx: &Cx, id: u32, data: &[u8]) {
    if let Some(h) = cx.wk.parent.borrow().as_ref().and_then(|p| p.workers.get(&id)) {
        let _ = h.down.send(Down::Idb(data.to_vec()));
    }
}

/// Respuestas de Cache Storage para el worker `id`.
#[doc(hidden)] // interno de sillar-webapi
pub fn cache_to_worker(cx: &Cx, id: u32, data: &[u8]) {
    if let Some(h) = cx.wk.parent.borrow().as_ref().and_then(|p| p.workers.get(&id)) {
        let _ = h.down.send(Down::Cache(data.to_vec()));
    }
}

/// Novedad de `BroadcastChannel` o Web Locks para el worker `id`.
#[doc(hidden)] // interno de sillar-webapi
pub fn coord_to_worker(cx: &Cx, id: u32, ev: crate::host::CoordEvent) {
    if let Some(h) = cx.wk.parent.borrow().as_ref().and_then(|p| p.workers.get(&id)) {
        let _ = h.down.send(Down::Coord(ev));
    }
}

/// Novedad de una conexion WebSocket abierta por un worker: devuelve si lo era.
#[doc(hidden)] // interno de sillar-webapi
pub fn route_ws(cx: &Cx, id: crate::host::WsId, n: &crate::host::WsNotice) -> bool {
    let mut slot = cx.wk.parent.borrow_mut();
    let Some(p) = slot.as_mut() else { return false };
    let Some(&(w, wid)) = p.ws_routes.get(&id) else { return false };
    if matches!(n, crate::host::WsNotice::Closed { .. }) {
        p.ws_routes.remove(&id);
    }
    if let Some(h) = p.workers.get(&w) {
        let _ = h.down.send(Down::Ws(wid, n.clone()));
    }
    true
}

/// Respuesta de red para una peticion de un worker: devuelve si lo era.
#[doc(hidden)] // interno de sillar-webapi
pub fn route_head(cx: &Cx, id: RequestId, head: &ResponseHead) -> bool {
    route(cx, id, false, |wid| Down::Head(wid, head.clone()))
}
#[doc(hidden)] // interno de sillar-webapi
pub fn route_timing(cx: &Cx, id: RequestId, t: &crate::host::ResourceTiming) -> bool {
    route(cx, id, false, |wid| Down::Timing(wid, t.clone()))
}
#[doc(hidden)] // interno de sillar-webapi
pub fn route_body(cx: &Cx, id: RequestId, b: &crate::host::BodyTiming) -> bool {
    route(cx, id, false, |wid| Down::Body(wid, b.clone()))
}
#[doc(hidden)] // interno de sillar-webapi
pub fn route_upload(cx: &Cx, id: RequestId, sent: u64) -> bool {
    route(cx, id, false, |wid| Down::Upload(wid, sent))
}
#[doc(hidden)] // interno de sillar-webapi
pub fn route_data(cx: &Cx, id: RequestId, data: &[u8]) -> bool {
    route(cx, id, false, |wid| Down::Data(wid, data.to_vec()))
}
#[doc(hidden)] // interno de sillar-webapi
pub fn route_done(cx: &Cx, id: RequestId, ok: bool) -> bool {
    route(cx, id, true, |wid| Down::Done(wid, ok))
}
fn route(cx: &Cx, id: RequestId, last: bool, f: impl FnOnce(u64) -> Down) -> bool {
    let mut slot = cx.wk.parent.borrow_mut();
    let Some(p) = slot.as_mut() else { return false };
    let Some(&(w, wid, _)) = p.routes.get(&id) else { return false };
    if last {
        p.routes.remove(&id);
    }
    if let Some(h) = p.workers.get(&w) {
        let _ = h.down.send(f(wid));
    }
    true
}

/// La zona horaria de la ventana, de sus documentos en blanco y de los hilos de todos ellos (al
/// crearla y cuando cambia en el equipo). Cada hilo la pone en su runtime y la pasa a los suyos.
#[doc(hidden)] // interno de sillar-webapi
pub fn set_time_zone(cx: &Cx, changes: &[(i64, i32)], name: &str) {
    for cx in crate::blank::family(cx) {
        *cx.wk.time_zone.borrow_mut() = changes.to_vec();
        *cx.wk.zone.borrow_mut() = name.to_string();
        if let Some(p) = cx.wk.parent.borrow().as_ref() {
            for h in p.workers.values() {
                let _ = h.down.send(Down::TimeZone(changes.to_vec(), name.to_string()));
            }
        }
    }
}

// ---- lado del worker ----

/// `Host` del worker: reloj propio, red y consola a traves de la ventana, criptografia del
/// integrador. Lo demas (geometria, almacenamiento, navegacion) no existe en un worker.
#[doc(hidden)] // interno de sillar-webapi
pub struct WorkerHost {
    pub child: Rc<Child>,
    pub start: Instant,
    /// `self.fonts` y los lienzos, desde que se usan.
    pub fonts: Option<Box<dyn sillar_webapi_host::fonts::ScriptFonts>>,
}

impl Host for WorkerHost {
    fn cookie_get(&mut self) -> String {
        self.child.services.cookie_get()
    }
    fn cookie_set(&mut self, cookie: &str) {
        self.child.services.cookie_set(cookie);
    }
    fn can_play_type(&mut self, mime: &str) -> &'static str {
        self.child.services.can_play_type(mime)
    }
    fn mse_webm(&mut self, mime: &str) -> bool {
        self.child.services.mse_webm(mime)
    }
    fn now(&mut self) -> f64 {
        self.start.elapsed().as_secs_f64() * 1000.0
    }
    fn console(&mut self, level: ConsoleLevel, message: &str, source: &str, line: u32) {
        self.child.send(Up::Console(level, message.to_string(), source.to_string(), line));
    }
    fn refused_import(&mut self, url: &str, from: Option<&str>) {
        self.child.send(Up::RefusedImport(url.to_string(), from.map(str::to_string)));
    }
    fn fetch(&mut self, mut request: FetchRequest) -> Option<RequestId> {
        if self.child.closing() {
            return None;
        }
        // El script principal de un worker de modulo tambien pasa por aqui.
        if !(request.destination == Destination::Worker && request.url == self.child.referrer.borrow().asked) {
            self.child.refer(&mut request.referrer);
        }
        let id = self.child.next_id();
        self.child.send(Up::Fetch(id, Box::new(request.into())));
        Some(id)
    }
    fn abort_fetch(&mut self, id: RequestId) {
        self.child.send(Up::Abort(id));
    }
    fn net_read(&mut self, id: RequestId, bytes: usize) {
        self.child.send(Up::NetRead(id, bytes));
    }
    fn idb_send(&mut self, _ctx: u32, data: Vec<u8>) {
        if !self.child.closing() {
            self.child.send(Up::Idb(data));
        }
    }
    fn cache_send(&mut self, _ctx: u32, data: Vec<u8>) {
        if !self.child.closing() {
            self.child.send(Up::Cache(data));
        }
    }
    fn sw_send(&mut self, _ctx: u32, data: Vec<u8>) {
        if !self.child.closing() {
            self.child.send(Up::Sw(data));
        }
    }
    fn coord_send(&mut self, ctx: u32, op: crate::host::CoordOp) {
        // Los de un worker anidado no llegan al navegador (no tienen numero propio alli).
        if ctx == 0 && !self.child.closing() {
            self.child.send(Up::Coord(op));
        }
    }
    fn ws_open(&mut self, request: crate::host::WsOpen) -> Option<crate::host::WsId> {
        if self.child.closing() {
            return None;
        }
        let id = self.child.next_id();
        self.child.send(Up::WsOpen(id, request));
        Some(id)
    }
    fn ws_send(&mut self, id: crate::host::WsId, data: crate::host::WsData) {
        self.child.send(Up::WsSend(id, data));
    }
    fn ws_close(&mut self, id: crate::host::WsId, code: Option<u16>, reason: &str) {
        self.child.send(Up::WsClose(id, code, reason.to_string()));
    }
    fn ws_abort(&mut self, id: crate::host::WsId) {
        self.child.send(Up::WsAbort(id));
    }
    fn random_bytes(&mut self, out: &mut [u8]) {
        self.child.services.random_bytes(out);
    }
    fn digest(&mut self, algorithm: crate::host::DigestAlgorithm, data: &[u8]) -> Option<Vec<u8>> {
        self.child.services.digest(algorithm, data)
    }
    fn webgl_backend(&mut self) -> Option<Box<dyn crate::WebGlBackend>> {
        self.child.services.webgl_backend()
    }
    fn script_fonts(&mut self, create: bool) -> Option<&mut dyn sillar_webapi_host::fonts::ScriptFonts> {
        if self.fonts.is_none() && create {
            self.fonts = self.child.services.script_fonts();
        }
        match self.fonts.as_mut() {
            Some(f) => Some(&mut **f),
            None => None,
        }
    }
    fn canvas_backend(&mut self) -> Option<Box<dyn crate::CanvasBackend>> {
        match self.script_fonts(true) {
            Some(f) => f.canvas_backend(),
            None => self.child.services.canvas_backend(),
        }
    }
    fn webgl2_enabled(&mut self) -> bool {
        self.child.services.webgl2_enabled()
    }
    // Sus peticiones van por `codec_up`, no por `codec_send`.
    fn video_codecs(&mut self) -> bool {
        self.child.video.is_some()
    }
    fn video_decodes(&mut self) -> bool {
        self.child.video == Some(true) && self.child.services.video_decodes()
    }
    // Un worker lee esperando en su hilo (`file_read` sin definir).
    fn file_read_now(&mut self, file: u64, offset: u64, len: u32) -> Option<Vec<u8>> {
        self.child.services.file_read_now(file, offset, len)
    }
    // Un `SharedWorker` y un service worker no son de un documento.
    fn private_files(&mut self) -> bool {
        !self.child.shared_worker && !self.child.service && self.child.services.private_files()
    }
}

/// Libera el presupuesto y avisa a la ventana al salir el hilo, pase lo que pase.
#[doc(hidden)] // interno de sillar-webapi
pub struct ExitGuard {
    pub id: u32,
    pub budget: Arc<Budget>,
    pub pending: Arc<AtomicUsize>,
    pub up: Sender<(u32, Up)>,
    pub services: Arc<dyn ThreadServices>,
}
impl Drop for ExitGuard {
    fn drop(&mut self) {
        drop_held();
        self.budget.live.fetch_sub(1, Ordering::SeqCst);
        self.pending.fetch_add(1, Ordering::SeqCst);
        if self.up.send((self.id, Up::Exited)).is_err() {
            self.pending.fetch_sub(1, Ordering::SeqCst);
        }
        self.services.wake();
    }
}

/// Descarga sincrona a traves de la ventana (script principal e `importScripts`). `Err(None)`
/// si el worker se cierra mientras espera.
#[doc(hidden)] // interno de sillar-webapi
/// `csp_src`: las fuentes de la CSP que cada redireccion tiene que cumplir.
pub fn fetch_sync(
    child: &Child,
    url: &str,
    destination: Destination,
    (mode, credentials): (&str, &str),
    check_mime: bool,
    csp_src: Vec<Vec<String>>,
) -> Result<String, Option<String>> {
    let id = child.next_id();
    let mut req = NetRequest {
        opaque_origin: false,
        url: url.to_string(),
        method: "GET".into(),
        headers: Vec::new(),
        body: None,
        mode: mode.into(),
        credentials: credentials.into(),
        cache: "default".into(),
        redirect: "follow".into(),
        referrer: Default::default(),
        integrity: String::new(),
        keepalive: false,
        destination,
        csp_src,
        paced: false,
        priority: Priority::Auto,
        progress: false,
        files: Vec::new(),
    };
    // El script principal lo pide quien creo el worker, y lleva su referente.
    if destination != Destination::Worker {
        child.refer(&mut req.referrer);
    }
    child.send(Up::Fetch(id, Box::new(req)));
    let (mut status, mut ct, mut bytes, mut too_big) = (0u16, None::<String>, Vec::new(), false);
    let failed = || Some(format!("Failed to load the worker script '{url}'."));
    loop {
        if child.closing() {
            child.send(Up::Abort(id));
            return Err(None);
        }
        let m = match child.down.recv_timeout(Duration::from_millis(200), false) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err(None),
        };
        match m {
            Down::Head(i, h) if i == id => {
                if destination == Destination::Worker {
                    child.script_from(&h);
                }
                *child.csp.borrow_mut() = sillar_webapi_host::csp::response_policies(&h.headers);
                child.opaque.set(h.response_type == "opaque");
                status = h.status;
                ct = h.headers.iter().find(|x| x.0.eq_ignore_ascii_case("content-type")).map(|x| x.1.clone());
            }
            Down::Data(i, d) if i == id => {
                if bytes.len() + d.len() > crate::scripts::MAX_SCRIPT_BYTES {
                    too_big = true;
                } else {
                    bytes.extend_from_slice(&d);
                }
            }
            Down::Done(i, ok) if i == id => {
                if !ok || too_big || !(status == 0 || (200..300).contains(&status)) {
                    return Err(failed());
                }
                if check_mime && let Some(t) = &ct {
                    let essence = t.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
                    if !crate::scripts::is_js_mime(&essence) {
                        return Err(Some(format!("Refused to execute script from '{url}' because its MIME type ('{essence}') is not executable.")));
                    }
                }
                let charset = ct.as_deref().and_then(|t| t.split(';').find_map(|x| x.trim().strip_prefix("charset=").map(|c| c.trim_matches('"').to_string())));
                return Ok(crate::scripts::decode(&bytes, charset.as_deref(), None));
            }
            Down::Terminate => {
                child.shared.closing.store(true, Ordering::SeqCst);
                return Err(None);
            }
            other => child.deferred.borrow_mut().push_back(other),
        }
    }
}

fn import_scripts(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let Some(c) = child(cx) else { return Err(cx.type_error(rt, "Illegal invocation")) };
    if c.module {
        return Err(cx.type_error(rt, "Failed to execute 'importScripts' on 'WorkerGlobalScope': Module scripts don't support importScripts()."));
    }
    let mut urls = Vec::new();
    for i in 0..call.args.len() {
        let s = crate::csp::trusted_text(cx, rt, call.arg(i), crate::csp::Trusted::ScriptUrl, "WorkerGlobalScope importScripts")?;
        match crate::page::resolve(cx, &s) {
            Some(u) => urls.push(u),
            None => {
                return Err(dom_err(cx, rt, "SyntaxError", &format!("Failed to execute 'importScripts' on 'WorkerGlobalScope': The URL '{s}' is invalid.")));
            }
        }
    }
    let doc = crate::page::doc_url(cx);
    for u in urls {
        let net_err = |cx: &Cx, rt: &mut Runtime| {
            dom_err(
                cx,
                rt,
                "NetworkError",
                &format!("Failed to execute 'importScripts' on 'WorkerGlobalScope': The script at '{}' failed to load.", u.as_str()),
            )
        };
        if !crate::csp::check(cx, "script-src-elem", u.as_str(), |p| p.allows_url(&u, &doc, "", false)) {
            return Err(net_err(cx, rt));
        }
        let mut muted = false;
        let src = if matches!(u.scheme(), "data" | "blob") {
            match crate::net::local_response(cx, rt, &u)? {
                Some((b, _)) => crate::scripts::decode(&b, None, None),
                None => return Err(net_err(cx, rt)),
            }
        } else {
            // Con cookies tambien de otro origen, como Chrome (la norma deja el modo por defecto).
            match fetch_sync(&c, u.as_str(), Destination::Script, ("no-cors", "include"), true, crate::csp::script_lists(cx, "")) {
                Ok(s) => {
                    muted = c.opaque.get();
                    s
                }
                Err(Some(_)) => return Err(net_err(cx, rt)),
                Err(None) => {
                    cx.terminated.set(true);
                    return Err(cx.hp().terminate);
                }
            }
        };
        rt.set_source_muted(muted);
        let r = rt.eval(&src, u.as_str());
        rt.set_source_muted(false);
        if let Err(e) = r {
            let v = cx.jerr(e);
            // Lo que lance un guion silenciado no llega a quien lo importo: un error de red.
            return Err(if muted && !cx.is_term(v) { net_err(cx, rt) } else { v });
        }
    }
    UNDEF
}

fn scope_post(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let Some(c) = child(cx) else { return Err(cx.type_error(rt, "Illegal invocation")) };
    need(cx, rt, call, 1, "postMessage")?;
    let transfer = transfer_arg(cx, rt, call.arg(1))?;
    let items = serialize(cx, rt, call.arg(0), transfer)?;
    // Tras `close()` la tarea en curso (y sus microtareas) aun entrega lo que mande; solo lo corta que
    // quien lo creo lo termine.
    if c.shared.closing.load(Ordering::SeqCst) {
        return UNDEF;
    }
    let size = message_size(&items);
    wait_room(cx, &c, size)?;
    c.shared.up_bytes.fetch_add(size, Ordering::SeqCst);
    c.shared.up_count.fetch_add(1, Ordering::SeqCst);
    c.send(Up::Message(items, size));
    UNDEF
}

/// Nombres del global que existen en un worker (los anadidos por este crate; los del
/// lenguaje se quedan todos).
const WORKER_GLOBALS: &[&str] = &[
    // Del lenguaje, pero solo con `crossOriginIsolated` (se publica despues de `before`).
    "SharedArrayBuffer",
    // Propiedad del propio global, que se crea al leerla por primera vez.
    "console",
    "EventTarget",
    "Event",
    "CustomEvent",
    "ErrorEvent",
    "MessageEvent",
    "PromiseRejectionEvent",
    "ProgressEvent",
    "DOMException",
    "DOMStringList",
    "QuotaExceededError",
    "AbortController",
    "AbortSignal",
    "MessageChannel",
    "MessagePort",
    "Blob",
    "File",
    "FileReader",
    "FileReaderSync",
    "FileList",
    "MediaSource",
    "MediaSourceHandle",
    "SourceBuffer",
    "SourceBufferList",
    "TimeRanges",
    "URL",
    "URLSearchParams",
    "URLPattern",
    "Origin",
    "FormData",
    "TextEncoder",
    "ByteLengthQueuingStrategy",
    "CompressionStream",
    "CountQueuingStrategy",
    "DecompressionStream",
    "ReadableByteStreamController",
    "ReadableStream",
    "ReadableStreamBYOBReader",
    "ReadableStreamBYOBRequest",
    "ReadableStreamDefaultController",
    "ReadableStreamDefaultReader",
    "TextDecoderStream",
    "TextEncoderStream",
    "TransformStream",
    "TransformStreamDefaultController",
    "WritableStream",
    "WritableStreamDefaultController",
    "WritableStreamDefaultWriter",
    "TextDecoder",
    "Headers",
    "Request",
    "Response",
    "XMLHttpRequest",
    "XMLHttpRequestEventTarget",
    "XMLHttpRequestUpload",
    "fetch",
    "setTimeout",
    "setInterval",
    "clearTimeout",
    "clearInterval",
    "queueMicrotask",
    "structuredClone",
    "Performance",
    "PerformanceEntry",
    "PerformanceMark",
    "PerformanceMeasure",
    "PerformanceObserver",
    "PerformanceObserverEntryList",
    "PerformanceResourceTiming",
    "PerformanceServerTiming",
    "Crypto",
    "SubtleCrypto",
    "CryptoKey",
    "WebAssembly",
    "DOMRect",
    "DOMRectReadOnly",
    "DOMPoint",
    "DOMPointReadOnly",
    "DOMMatrix",
    "DOMMatrixReadOnly",
    "DOMQuad",
    "WorkerGlobalScope",
    "DedicatedWorkerGlobalScope",
    "SharedWorkerGlobalScope",
    "WorkerNavigator",
    "WorkerLocation",
    "MediaCapabilities",
    "Permissions",
    "PermissionStatus",
    "NavigatorUAData",
    "NetworkInformation",
    "ImageData",
    "ImageBitmap",
    "ImageBitmapRenderingContext",
    "SecurityPolicyViolationEvent",
    "TrustedHTML",
    "TrustedScript",
    "TrustedScriptURL",
    "TrustedTypePolicy",
    "TrustedTypePolicyFactory",
    "FontFace",
    "FontFaceSet",
    "ImageDecoder",
    "ImageTrack",
    "ImageTrackList",
    "AudioData",
    "AudioDecoder",
    "VideoDecoder",
    "EncodedAudioChunk",
    "EncodedVideoChunk",
    "VideoColorSpace",
    "VideoFrame",
    "OffscreenCanvas",
    "OffscreenCanvasRenderingContext2D",
    "Path2D",
    "CanvasGradient",
    "CanvasPattern",
    "TextMetrics",
    "createImageBitmap",
    "WebSocket",
    "CloseEvent",
    "EventSource",
];
/// Lo que un worker tiene y un service worker no (como en Chrome).
const NOT_IN_SERVICE_WORKERS: &[&str] = &[
    "DedicatedWorkerGlobalScope",
    "SharedWorkerGlobalScope",
    "Worker",
    "XMLHttpRequest",
    "XMLHttpRequestEventTarget",
    "XMLHttpRequestUpload",
    "FileReaderSync",
    "ImageDecoder",
    "ImageTrack",
    "ImageTrackList",
    "AudioData",
    "AudioDecoder",
    "VideoDecoder",
    "EncodedAudioChunk",
    "EncodedVideoChunk",
    "VideoColorSpace",
    "VideoFrame",
];
/// Lo que un worker dedicado tiene y uno compartido no.
const NOT_IN_SHARED_WORKERS: &[&str] = &[
    "DedicatedWorkerGlobalScope",
    "MediaSource",
    "MediaSourceHandle",
    "SourceBuffer",
    "SourceBufferList",
    "TimeRanges",
    "ImageDecoder",
    "ImageTrack",
    "ImageTrackList",
    "AudioData",
    "AudioDecoder",
    "VideoDecoder",
    "EncodedAudioChunk",
    "EncodedVideoChunk",
    "VideoColorSpace",
    "VideoFrame",
];

pub(crate) fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    let et = reg.get("EventTarget");
    let w = Cls::new(cx, "Worker").parent(et).ctor(worker_ctor).method("postMessage", 1, worker_post).method("terminate", 0, worker_terminate);
    crate::events::handler_props(w, &["message", "messageerror", "error"]).obj(rt, reg);
    let sh = Cls::new(cx, "SharedWorker").parent(et).ctor(shared::ctor).getter("port", |cx, rt, call| {
        let class = cx.c().get("SharedWorker");
        if !matches!(rt.host_data(call.this), Some((c, _)) if c == class) {
            return Err(cx.type_error(rt, "Illegal invocation"));
        }
        cx.slot_get(rt, call.this, "port")
    });
    crate::events::handler_props(sh, &["error"]).obj(rt, reg);
    let mut loc = Cls::new(cx, "WorkerLocation");
    for p in ["href", "origin", "protocol", "host", "hostname", "port", "pathname", "search", "hash"] {
        loc = loc.getter(p, crate::window_api::loc_part(p));
    }
    loc.method("toString", 0, crate::window_api::loc_part("href")).obj(rt, reg);
    crate::window_api::navigator_common(Cls::new(cx, "WorkerNavigator"))
        .getter("permissions", |cx, rt, _| crate::window_api::plain(cx, rt, "Permissions", "permissions"))
        .obj(rt, reg);
    let scope = Cls::new(cx, "WorkerGlobalScope")
        .parent(et)
        .getter("self", |_, rt, _| Ok(rt.global_object()))
        .getter("location", crate::window_api::win_obj("WorkerLocation", "location"))
        .getter("navigator", crate::window_api::win_obj("WorkerNavigator", "navigator"))
        .getter("performance", crate::window_api::win_obj("Performance", "performance"))
        .getter("crypto", crate::window_api::win_obj("Crypto", "crypto"))
        .getter("isSecureContext", |cx, _, _| boolean(crate::page::secure_context(cx)))
        .getter("crossOriginIsolated", |cx, _, _| boolean(cx.page.borrow().cross_origin_isolated))
        .getter("origin", |cx, rt, _| {
            let o = cx.page.borrow().origin().serialize();
            sv(rt, &o)
        })
        .method("importScripts", 0, import_scripts)
        .getter("trustedTypes", |cx, rt, call| (crate::areas::areas().trusted_types)(cx, rt, call))
        .method("btoa", 1, crate::window_api::btoa)
        .method("atob", 1, crate::window_api::atob)
        .method("reportError", 1, |cx, rt, call| {
            need(cx, rt, call, 1, "reportError")?;
            crate::events::report_exception(cx, rt, call.arg(0))?;
            UNDEF
        });
    let scope = crate::events::handler_props(scope, &["error", "languagechange", "offline", "online", "rejectionhandled", "unhandledrejection"]).plain(rt, reg);
    let ded = Cls::new(cx, "DedicatedWorkerGlobalScope")
        .parent(scope)
        .getter("name", |cx, rt, _| {
            let n = child(cx).map(|c| c.name.clone()).unwrap_or_default();
            sv(rt, &n)
        })
        .method("postMessage", 1, scope_post)
        .method("close", 0, |cx, _, _| {
            if let Some(c) = child(cx) {
                c.closing.set(true);
            }
            UNDEF
        });
    crate::events::handler_props(ded, &["message", "messageerror"]).plain(rt, reg);
    let shared = Cls::new(cx, "SharedWorkerGlobalScope")
        .parent(scope)
        .getter("name", |cx, rt, _| {
            let n = child(cx).map(|c| c.name.clone()).unwrap_or_default();
            sv(rt, &n)
        })
        .method("close", 0, |cx, _, _| {
            if let Some(c) = child(cx) {
                c.closing.set(true);
            }
            UNDEF
        });
    crate::events::handler_props(shared, &["connect"]).plain(rt, reg);
    Ok(())
}

/// Cada miembro donde lo tiene Chrome (WebIDL, [Global]): los de `DedicatedWorkerGlobalScope` y
/// `SharedWorkerGlobalScope` y las interfaces, en el propio global; los de
/// `WindowOrWorkerGlobalScope`, en `WorkerGlobalScope.prototype`. Se pasan sin leerlos: leer el
/// descriptor de una interfaz perezosa la construiria.
fn own_scope_members(cx: &Cx, rt: &mut Runtime, scope: &str, service: bool) -> Res<()> {
    let g = rt.global_object();
    let proto = rt.class_prototype(cx.c().get(scope));
    let base = rt.class_prototype(cx.c().get("WorkerGlobalScope"));
    for k in rt.own_string_keys(proto).map_err(|e| cx.jerr(e))? {
        let global = k.starts_with(|c: char| c.is_ascii_uppercase()) || !service && (matches!(&*k, "name" | "close" | "postMessage") || k.starts_with("on"));
        if k != "constructor" && (global || proto != base) {
            rt.move_property(proto, if global { g } else { base }, &k, false).map_err(|e| cx.jerr(e))?;
        }
    }
    for k in ["clearInterval", "clearTimeout", "createImageBitmap", "fetch", "queueMicrotask", "scheduler", "setInterval", "setTimeout", "structuredClone"] {
        rt.move_property(g, base, k, true).map_err(|e| cx.jerr(e))?;
    }
    // Lo que WorkerNavigator no tiene de Navigator.
    let nav = rt.class_prototype(cx.c().get("WorkerNavigator"));
    for k in ["productSub", "vendor", "vendorSub"] {
        rt.delete_property(nav, k).map_err(|e| cx.jerr(e))?;
    }
    Ok(())
}

/// Convierte el global en `DedicatedWorkerGlobalScope`: prototipo nuevo y fuera todo lo que
/// no existe en un worker. `before` son los nombres propios del global antes de registrar
/// las clases (los del lenguaje).
#[doc(hidden)] // interno de sillar-webapi
pub fn setup_scope(cx: &Cx, rt: &mut Runtime, before: &[String], link: Rc<Child>) -> Res<()> {
    if link.worklet {
        return worklet::setup_scope(cx, rt, before, link);
    }
    let g = rt.global_object();
    // El de un service worker es `ServiceWorkerGlobalScope`, que pone su area sobre
    // `WorkerGlobalScope`.
    let scope = match (link.service, link.shared_worker) {
        (true, _) => "WorkerGlobalScope",
        (_, true) => "SharedWorkerGlobalScope",
        _ => "DedicatedWorkerGlobalScope",
    };
    let proto = rt.class_prototype(cx.c().get(scope));
    let f = cx.misc(rt, "setProto");
    call(cx, rt, f, Value::UNDEFINED, &[g, proto])?;
    rt.set_global_interface(cx.c().get(scope));
    let now = global_names(rt).map_err(|e| cx.jerr(e))?;
    for name in now {
        if before.contains(&name)
            || WORKER_GLOBALS.contains(&name.as_str())
            || (crate::areas::areas().lazy_is_global)(&name)
            || (crate::areas::areas().webgl_is_global)(&name)
        {
            continue;
        }
        rt.delete_property(g, &name).map_err(|e| cx.jerr(e))?;
    }
    let gone: &[&str] = match (link.service, link.shared_worker) {
        (true, _) => NOT_IN_SERVICE_WORKERS,
        (_, true) => NOT_IN_SHARED_WORKERS,
        _ => &["SharedWorkerGlobalScope", "TimeRanges"],
    };
    for name in gone {
        rt.delete_property(g, name).map_err(|e| cx.jerr(e))?;
    }
    // IndexedDB y las demas perezosas, y Cache Storage, se instalan en el prototipo del global, que acaba de cambiar.
    (crate::areas::areas().lazy_install)(&cx.self_rc(), rt)?;
    (crate::areas::areas().cache_install)(&cx.self_rc(), rt)?;
    own_scope_members(cx, rt, scope, link.service)?;
    cx.cv.set_budget(link.canvas_budget.clone());
    *cx.wk.child.borrow_mut() = Some(link);
    // Lo instalado despues de cambiar de ambito.
    rt.brand_built_classes(|name| crate::brands::member_flags("Window", name));
    Ok(())
}
