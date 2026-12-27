//! El hilo de un `AudioWorklet`: un worker de otro tipo. No tiene objeto `Worker` (lo crea y lo
//! cierra el contexto de audio), su global es `AudioWorkletGlobalScope` sobre una lista cerrada, y
//! lo que manda a la pagina por sus puertos no espera sitio: lo que no cabe se descarta. Sus
//! mensajes propios (modulos, procesadores, muestras) los entiende `sillar-webapi-audio`.

use super::*;
use sillar_shmem::pool::Charge;
use std::any::Any;

/// Un mensaje de `sillar-webapi-audio`; aqui no se mira.
pub type Payload = Box<dyn Any + Send>;

/// Bytes de mensajes del procesador sin atender por la pagina, por contexto. Salen ademas del
/// fondo de sus workers.
const MAX_PORT_BYTES: usize = MAX_QUEUED_BYTES;
/// Y mensajes: muy holgado, solo contra abusos (una grabadora manda 375 por segundo).
const MAX_PORT_MESSAGES: usize = 1 << 20;

/// Lo que de un worklet deja fuera de su global, ademas de lo del lenguaje.
const GLOBALS: &[&str] = &[
    "SharedArrayBuffer",
    "console",
    "Event",
    "EventTarget",
    "MessageEvent",
    "MessagePort",
    "QuotaExceededError",
    "ByteLengthQueuingStrategy",
    "CountQueuingStrategy",
    "ReadableByteStreamController",
    "ReadableStream",
    "ReadableStreamBYOBReader",
    "ReadableStreamBYOBRequest",
    "ReadableStreamDefaultController",
    "ReadableStreamDefaultReader",
    "TransformStream",
    "TransformStreamDefaultController",
    "WritableStream",
    "WritableStreamDefaultController",
    "WritableStreamDefaultWriter",
    "WebAssembly",
];

/// Arranca el hilo, que recibe `audio`. `None` si la pagina ya tiene demasiados workers o no se
/// pueden crear.
pub fn start_worklet(cx: &Cx, rt: &mut Runtime, audio: Payload) -> Option<u32> {
    let services = cx.host().thread_services()?;
    let url = crate::page::policy_url(cx);
    let mut slot = cx.wk.parent.borrow_mut();
    let p = slot.get_or_insert_with(|| new_parent(cx, services));
    if p.budget.live.load(Ordering::SeqCst) >= MAX_WORKERS || !p.budget.pool.has_room(WORKER_START_BYTES) {
        return None;
    }
    let id = super::next_worker(cx);
    let (dtx, drx) = wait::channel();
    let shared = Arc::new(Shared::starting());
    let page = cx.page.borrow();
    let now = cx.host().now();
    let init = Init {
        id,
        url: url.as_str().to_string(),
        name: String::new(),
        module: true,
        credentials: "same-origin".into(),
        languages: page.languages.clone(),
        time_origin: page.time_origin + now,
        started: std::time::Instant::now(),
        cross_origin_isolated: page.cross_origin_isolated,
        data_blocked: page.data_blocked,
        time_zone: cx.wk.time_zone.borrow().clone(),
        zone: cx.wk.zone.borrow().clone(),
        origin: page.frame.origin.as_ref().map(|o| o.serialize()),
        csp: page.scripts.policies.clone(),
        source: None,
        service: None,
        shared_worker: false,
        worklet: Some(audio),
        up: p.tx.clone(),
        down: drx,
        wake: dtx.clone(),
        shared: shared.clone(),
        budget: p.budget.clone(),
        on_screen: cx.wk.on_screen.clone(),
        pending: p.pending.clone(),
        services: p.services.clone(),
        canvas_budget: cx.cv.budget(),
        canvas_noise: !cx.cv.no_noise.get(),
        video: None,
        budget_clock: rt.budget_clock(),
    };
    drop(page);
    p.budget.live.fetch_add(1, Ordering::SeqCst);
    let spawned =
        std::thread::Builder::new().name("sillar-worklet".into()).stack_size(WORKER_STACK_BYTES).spawn(move || (crate::areas::areas().worker_main)(init));
    if spawned.is_err() {
        p.budget.live.fetch_sub(1, Ordering::SeqCst);
        return None;
    }
    p.workers.insert(id, Handle { down: dtx, shared, obj: None, val: Value::UNDEFINED, data: 0 });
    Some(id)
}

/// Manda `msg` al worklet `id`, con lo serializado para el (`items`: sus puertos pasan a ser
/// suyos).
pub fn worklet_send(cx: &Cx, id: u32, msg: Payload, items: Vec<Item>) {
    let mut slot = cx.wk.parent.borrow_mut();
    let Some(p) = slot.as_mut() else { return };
    let Some(h) = p.workers.get(&id).filter(|h| !h.shared.closing.load(Ordering::SeqCst)) else { return };
    let ports = port_ids(&items);
    let _ = h.down.send(Down::Audio(msg, items));
    for (pid, peer) in ports {
        p.owners.insert(pid, id);
        p.owners.entry(peer).or_insert(0);
    }
}

/// Algo que despierta al worklet `id` desde otro hilo.
pub fn worklet_waker(cx: &Cx, id: u32) -> Option<Box<dyn Fn() + Send + Sync>> {
    let down = cx.wk.parent.borrow().as_ref()?.workers.get(&id)?.down.clone();
    Some(Box::new(move || {
        let _ = down.send(Down::Wake);
    }))
}

/// Este contexto es el hilo de un `AudioWorklet`.
#[doc(hidden)] // interno de sillar-webapi
pub fn is_worklet(cx: &Cx) -> bool {
    child(cx).is_some_and(|c| c.worklet)
}

/// Cierra el worklet `id`: corta lo que ejecute y su hilo acaba.
pub fn stop_worklet(cx: &Cx, id: u32) {
    terminate(cx, id);
}

/// Del worklet a su contexto, en la pagina.
pub fn worklet_up(cx: &Cx, msg: Payload) {
    if let Some(c) = child(cx) {
        c.send(Up::Audio(msg));
    }
}

/// Un mensaje de puerto del worklet. Sin sitio (una pagina que no lee) se descarta, sin esperar:
/// el hilo del sonido no puede parar.
pub(super) fn port_up(cx: &Cx, rt: &mut Runtime, c: &Child, target: u64, items: Vec<Item>, size: usize) {
    let full = c.shared.up_count.load(Ordering::SeqCst) >= MAX_PORT_MESSAGES || c.shared.up_bytes.load(Ordering::SeqCst).saturating_add(size) > MAX_PORT_BYTES;
    let Some(charge) = (!full).then(|| Charge::take(size)).flatten() else {
        discard(cx, rt, &items);
        if !c.shared.dropped.swap(true, Ordering::SeqCst) {
            cx.console(ConsoleLevel::Warn, "Messages from an AudioWorklet were dropped: the page is not reading them.");
        }
        return;
    };
    c.shared.up_bytes.fetch_add(size, Ordering::SeqCst);
    c.shared.up_count.fetch_add(1, Ordering::SeqCst);
    c.send(Up::WorkletPort(target, items, size, charge));
}

/// Los puertos que iban en un mensaje descartado quedan cerrados: ya no se guarda nada para ellos
/// y su otro extremo, si esta aqui, deja de mandarles.
fn discard(cx: &Cx, rt: &mut Runtime, items: &[Item]) {
    for (id, peer) in port_ids(items) {
        cx.wk.transit.borrow_mut().remove(&id);
        let other = cx.wk.ports.borrow_mut().remove(&peer);
        if let Some(d) = other.as_ref().and_then(|r| port_data(cx, rt, r.get(rt)))
            && let Some(ObjData::Port(p)) = cx.s.borrow_mut().objs.get_mut(d)
        {
            p.closed = true;
        }
    }
}

/// El global de un `AudioWorklet`: el lenguaje y [`GLOBALS`]. Lo demas lo pone
/// `sillar-webapi-audio`.
#[doc(hidden)] // interno de sillar-webapi
pub fn setup_scope(cx: &Cx, rt: &mut Runtime, before: &[String], link: Rc<Child>) -> Res<()> {
    let g = rt.global_object();
    for name in global_names(rt).map_err(|e| cx.jerr(e))? {
        if before.contains(&name) || GLOBALS.contains(&name.as_str()) {
            continue;
        }
        rt.delete_property(g, &name).map_err(|e| cx.jerr(e))?;
    }
    // Como en Chrome, este hilo no puede pararse en `Atomics.wait`.
    rt.set_can_block(false);
    *cx.wk.child.borrow_mut() = Some(link);
    Ok(())
}
