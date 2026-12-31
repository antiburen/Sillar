//! Hilo de un worker (dedicado, compartido o de servicio): crea su ventana (`Window`) y atiende su bucle de eventos. Lo
//! arranca `worker` por el enganche `worker_main` (ver `areas`).

use crate::host::Destination;
use crate::worker::*;
use crate::worklet_priority::Priority;
use sillar_js::Value;
use sillar_url::Url;
use sillar_webapi_core::worker::worklet_up as worker_up;
use sillar_webapi_host::fonts::FontResponse;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

pub(crate) fn thread_main(init: Init) {
    sillar_js::set_thread_stack_budget(sillar_webapi_core::worker::WORKER_SCRIPT_STACK_BYTES);
    let pool = init.budget.pool.clone();
    set_thread_pool(pool.clone());
    let _guard = ExitGuard { id: init.id, budget: init.budget.clone(), pending: init.pending.clone(), up: init.up.clone(), services: init.services.clone() };
    let child = Rc::new(Child {
        id: init.id,
        opaque_origin: init.origin.as_deref() == Some("null"),
        up: init.up,
        down: init.down,
        shared: init.shared,
        on_screen: init.on_screen,
        pending: init.pending,
        services: init.services,
        next_req: Cell::new(0),
        deferred: RefCell::default(),
        module: init.module,
        name: init.name,
        service: init.service.is_some(),
        shared_worker: init.shared_worker,
        worklet: init.worklet.is_some(),
        closing: Cell::new(false),
        started: Cell::new(false),
        failed: Cell::new(false),
        canvas_budget: init.canvas_budget,
        video: init.video,
        csp: RefCell::default(),
        opaque: Default::default(),
        referrer: RefCell::new(ScriptReferrer::new(&init.url)),
    });
    let worklet = init.worklet.and_then(sillar_webapi_audio::worklet::Thread::new);
    if child.closing() {
        return;
    }
    let host = WorkerHost { child: child.clone(), start: init.started, fonts: None };
    let options = crate::WindowOptions {
        url: init.url.clone(),
        referrer: String::new(),
        content_type: "text/html".into(),
        charset: "UTF-8".into(),
        languages: init.languages,
        limits: sillar_js::Limits { heap_bytes: WORKER_HEAP_BYTES, ..sillar_js::Limits::default() },
        csp: Vec::new(),
        // Solo el de un service worker lee cookies (`cookieStore`).
        cookies_allowed: init.service.is_some(),
        data_blocked: init.data_blocked,
        time_origin: init.time_origin,
        cross_origin_isolated: init.cross_origin_isolated,
        origin: init.origin,
        canvas_noise: init.canvas_noise,
        budget_clock: init.budget_clock,
        ..crate::WindowOptions::default()
    };
    // Las redirecciones del script principal cumplen el `worker-src` de quien lo creo.
    let worker_lists = sillar_webapi_host::csp::enforced_lists(&init.csp, |p| p.worker_list());
    let mut w = match crate::Window::new_worker(Box::new(host), options, child.clone(), init.csp) {
        Ok(w) => w,
        Err(e) => {
            child.send(Up::LoadError(format!("The worker could not be started: {e}")));
            return;
        }
    };
    // Desde aqui su monton sale del fondo comun, segun lo usa.
    if !w.runtime().set_heap_pool(pool) {
        child.send(Up::LoadError("The worker could not be started: the page's workers use too much memory.".into()));
        return;
    }
    w.runtime().set_timezone_seconds(&init.time_zone);
    w.runtime().set_timezone_name(&init.zone);
    // `Atomics.waitAsync`: el `notify` de otro hilo despierta la espera del canal. El envio
    // tambien mantiene abierto el canal, que la ventana cierra con `Terminate`.
    let wake = init.wake;
    w.runtime().set_async_waker(std::sync::Arc::new(move || {
        let _ = wake.send(Down::Wake);
    }));
    if let Ok(mut g) = child.shared.interrupt.lock() {
        *g = Some(w.runtime().interrupt_handle());
    }
    if child.closing() {
        return;
    }
    // Un worklet no tiene script principal: pone su global y atiende lo que le manden.
    if let Some(worklet) = &worklet {
        w.runtime().set_time_budget(worklet.time_budget());
        let scope = worklet.scope();
        if w.run(move |cx, rt| sillar_webapi_audio::worklet::install(&cx.self_rc(), rt, scope).is_ok()) == Some(true) {
            child.started.set(true);
            event_loop(&mut w, &child, false, Some(worklet));
        }
        return;
    }
    // El global de un service worker, antes de su script.
    if let Some(start) = init.service {
        w.run(move |cx, rt| {
            let _ = (sillar_webapi_core::areas::areas().service_scope)(&cx.self_rc(), rt, &start);
        });
    }
    // Script principal.
    let url = Url::parse(&init.url).ok();
    let credentials = init.credentials;
    let net_module = child.module && init.source.is_none();
    if child.module {
        let src = init.source.map(|b| crate::scripts::decode(&b, None, None));
        w.run(move |cx, rt| match (src, url) {
            (Some(s), Some(u)) => crate::modules::start_worker_inline(cx, rt, &s, u),
            (None, Some(u)) => crate::modules::start_worker(cx, rt, &u, credentials == "include"),
            _ => load_failed(cx, "The worker script URL is invalid."),
        });
    } else {
        let src = match init.source {
            Some(b) => Ok(crate::scripts::decode(&b, None, None)),
            None => fetch_sync(&child, &init.url, Destination::Worker, ("same-origin", &credentials), true, worker_lists).inspect(|_| {
                // Un worker de red se rige por la CSP de su propia respuesta (`blob:` y `data:`
                // heredan la de quien lo creo).
                let own = child.csp.take();
                w.run(move |cx, _| cx.page.borrow_mut().scripts.policies = own);
            }),
        };
        match src {
            Ok(s) => {
                let name = init.url.clone();
                // Como el estandar: el de un `SharedWorker` que no compila no llega a correr.
                if child.shared_worker
                    && let Err(e) = w.runtime().check_syntax_of(&s, &name, false)
                {
                    child.send(Up::LoadError(format!("Uncaught {e}")));
                    return;
                }
                w.run(move |cx, rt| {
                    let _ = crate::scripts::run_source(cx, rt, &s, &name);
                });
                child.started.set(true);
                service_evaluated(&mut w, &child);
            }
            Err(Some(msg)) => {
                child.send(Up::LoadError(msg));
                if child.service {
                    w.run(|cx, rt| (sillar_webapi_core::areas::areas().service_evaluated)(cx, rt, false));
                }
                return;
            }
            Err(None) => return,
        }
    }
    event_loop(&mut w, &child, net_module, None);
}

/// Un service worker dice al navegador si su script principal corrio bien.
fn service_evaluated(w: &mut crate::Window, child: &Child) {
    if child.service && !child.closing() {
        let ok = !child.failed.get();
        w.run(move |cx, rt| (sillar_webapi_core::areas::areas().service_evaluated)(cx, rt, ok));
    }
}

/// Bucle de eventos del worker.
/// `net_module`: worker de modulo de red. Su primera peticion es la de su script principal, y la
/// CSP de esa respuesta lo rige desde que el grafo esta completo (los `import` estaticos se
/// juzgan con la de quien lo creo, como en el estandar).
fn event_loop(w: &mut crate::Window, child: &Rc<Child>, net_module: bool, worklet: Option<&sillar_webapi_audio::worklet::Thread>) {
    let mut held: VecDeque<Down> = VecDeque::new();
    let mut own_csp = None;
    let mut swept = 0;
    let mut priority = Priority::new(worklet.map_or(Duration::ZERO, |w| w.quantum()));
    // Cuando toca volver a calcular el sonido de un worklet.
    let mut due: Option<Instant> = None;
    loop {
        if child.closing() {
            return;
        }
        if worklet.is_some() {
            child.shared.turns.fetch_add(1, Ordering::SeqCst);
        }
        // Lo que llego: primero lo aplazado, luego el canal.
        let mut inbox: Vec<Down> = child.deferred.borrow_mut().drain(..).collect();
        if child.started.get() {
            inbox.extend(held.drain(..));
        }
        while let Ok(m) = child.down.try_recv() {
            inbox.push(m);
            if inbox.len() >= 256 {
                break;
            }
        }
        let arrived = inbox.len();
        // Desde aqui hasta el sonido puede correr codigo de la pagina (ver `worklet_priority`).
        let began = priority.begin();
        for m in inbox {
            if child.closing() {
                return;
            }
            match m {
                Down::Terminate => return,
                Down::TimeZone(changes, name) => w.set_timezone(&changes, &name),
                // Solo despierta: `run_tasks` resuelve la espera.
                Down::Wake => {}
                Down::Message(items) => {
                    if !child.started.get() {
                        held.push_back(Down::Message(items));
                        continue;
                    }
                    // A la cola, con las demas tareas: se sirven por orden de llegada.
                    w.queue_task(Box::new(move |cx, rt| {
                        let g = rt.global_object();
                        match deserialize_ports(cx, rt, items) {
                            Ok((v, ports)) => crate::eventloop::deliver_message_ports(cx, rt, g, v, "", Value::NULL, &ports),
                            Err(e) if cx.is_term(e) => Err(e),
                            Err(_) => crate::events::fire_at(cx, rt, g, "messageerror", false, false).map(|_| ()),
                        }
                    }));
                }
                Down::Expect(ids) => w.run(move |cx, _| sillar_webapi_core::worker::expect_ports(cx, &ids)).unwrap_or_default(),
                Down::Port(target, items) => {
                    if !child.started.get() {
                        held.push_back(Down::Port(target, items));
                        continue;
                    }
                    w.queue_task(Box::new(move |cx, rt| port_incoming(cx, rt, target, items)));
                }
                Down::Head(id, head) => {
                    if net_module && id == 1 && !child.started.get() {
                        own_csp = Some(sillar_webapi_host::csp::response_policies(&head.headers));
                        child.script_from(&head);
                    }
                    if !sillar_webapi_fonts::response(w.cx(), id, FontResponse::Status(matches!(head.status, 0 | 200..=299))) {
                        w.fetch_response(id, &head);
                    }
                }
                Down::Timing(id, t) => w.resource_timing(id, &t),
                Down::Body(id, b) => w.body_timing(id, &b),
                Down::Data(id, data) => {
                    if !sillar_webapi_fonts::response(w.cx(), id, FontResponse::Data(&data)) {
                        w.fetch_data(id, &data);
                    }
                }
                Down::Upload(id, sent) => w.upload_sent(id, sent),
                Down::Done(id, ok) => {
                    if !sillar_webapi_fonts::response(w.cx(), id, FontResponse::Done(ok)) {
                        w.fetch_finished(id, ok);
                    }
                }
                Down::Connect(port, peer) => {
                    if !child.started.get() {
                        held.push_back(Down::Connect(port, peer));
                        continue;
                    }
                    w.queue_task(Box::new(move |cx, rt| fire_connect(cx, rt, port, peer)));
                }
                Down::Sw(data) => {
                    if !child.started.get() {
                        held.push_back(Down::Sw(data));
                        continue;
                    }
                    w.queue_task(Box::new(move |cx, rt| (sillar_webapi_core::areas::areas().service_receive)(cx, rt, &data)));
                }
                Down::Idb(data) => w.idb_message(0, &data),
                Down::Cache(data) => w.cache_message(0, &data),
                Down::Coord(ev) => w.coord_event(0, ev),
                Down::Codec(decoder, ev) => w.codec_event(decoder, ev),
                Down::Ws(id, n) => w.ws_notice(id, n),
                Down::Audio(msg, items) => {
                    if let Some(worklet) = worklet {
                        worklet.message(w.cx(), msg, items);
                    }
                }
                Down::Media(m) => {
                    if matches!(m, MediaDown::Time(..)) {
                        child.shared.media_times.fetch_sub(1, Ordering::SeqCst);
                    }
                    w.media_down(m);
                }
            }
        }
        if child.closing() {
            return;
        }
        if child.module && !child.started.get() {
            let ready = w.run(|cx, _| cx.page.borrow().scripts.modules.worker_main.is_some()).unwrap_or(false);
            if ready && let Some(own) = own_csp.take() {
                w.run(move |cx, _| cx.page.borrow_mut().scripts.policies = own);
            }
            let ran = w.run(|cx, rt| crate::modules::run_worker_main(cx, rt).unwrap_or(true)).unwrap_or(true);
            if ran {
                child.started.set(true);
                service_evaluated(w, child);
                continue;
            }
        }
        // Lo que llego y algo mas; una tarea puede cerrar el worker y ahi se para.
        for _ in 0..arrived + 16 {
            if w.run_tasks(1) == 0 || child.closing() {
                break;
            }
        }
        if child.closing() {
            return;
        }
        // Las fuentes que pidio lo que acaba de correr, y el aviso de las que llegaron.
        if w.run(sillar_webapi_fonts::pump).unwrap_or(false) {
            w.queue_task(Box::new(sillar_webapi_fonts::changed));
            continue;
        }
        // Lo que se haya recogido suelta lo que sujetaba fuera del monton.
        let gcs = w.runtime().gc_count();
        if gcs != swept {
            swept = gcs;
            sweep_held();
        }
        // Un worklet: los `addModule` que ya estan y el sonido que toque.
        if worklet.is_some() && sillar_webapi_core::modules::has_worklet_modules(w.cx()) {
            w.run(sillar_webapi_audio::worklet::modules);
        }
        priority.end(began);
        let sound = worklet.and_then(|worklet| {
            // Un mensaje que llega antes de que toque se atiende, pero no adelanta el calculo: entre
            // dos calculos el hilo descansa su parte.
            if let Some(left) = due.and_then(|due| due.checked_duration_since(Instant::now())).filter(|left| !left.is_zero()) {
                return Some(left);
            }
            let began = Instant::now();
            let (wait, up) = worklet.render(&mut |job| priority.process(job.frame, || w.run(move |cx, rt| sillar_webapi_audio::worklet::process(cx, rt, job))));
            priority.rendered(wait.is_some(), began.elapsed());
            if let Some(up) = up {
                worker_up(w.cx(), up);
            }
            due = wait.map(|wait| Instant::now() + wait);
            wait
        });
        if child.closing() {
            return;
        }
        // Espera hasta el proximo temporizador o mensaje.
        let wait = match w.next_wakeup() {
            Some(t) => {
                let now = w.now_ms();
                Duration::from_secs_f64(((t - now).max(0.0) / 1000.0).min(3600.0))
            }
            None => Duration::from_secs(3600),
        };
        let wait = sound.map_or(wait, |s| s.min(wait));
        if wait.is_zero() || !child.deferred.borrow().is_empty() {
            continue;
        }
        if !held.is_empty() && child.started.get() {
            continue;
        }
        // Con sonido la espera es precisa este la pestana delante o no.
        let precise = wait < sillar_sys::wait::SOON && (sound.is_some() || child.on_screen.load(Ordering::Relaxed));
        // Ni el sonido ni un worker sin nada que hacer en un segundo retienen a quien lleve el reloj
        // de la pagina.
        child.shared.busy.store(sound.is_none() && wait < Duration::from_secs(1), Ordering::SeqCst);
        let received = child.down.recv_timeout(wait, precise);
        if sound.is_none() || received.is_ok() {
            child.shared.busy.store(true, Ordering::SeqCst);
        }
        match received {
            Ok(m) => child.deferred.borrow_mut().push_back(m),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::ThreadServices;
    use sillar_webapi_core::worker::{ScriptReferrer, Shared};
    use std::sync::Arc;

    struct Silent;
    impl ThreadServices for Silent {
        fn random_bytes(&self, out: &mut [u8]) {
            out.fill(1);
        }
        fn wake(&self) {}
    }

    /// El global recien puesto de un worker de cada clase.
    fn fresh(module: bool, service: bool, shared_worker: bool) -> crate::Window {
        let url = "https://example.test/w.js";
        let (up, _) = std::sync::mpsc::channel();
        let (_, down) = sillar_sys::wait::channel();
        let child = Rc::new(Child {
            id: 1,
            opaque_origin: false,
            up,
            down,
            shared: Arc::new(Shared::starting()),
            on_screen: Default::default(),
            pending: Default::default(),
            services: Arc::new(Silent),
            next_req: Cell::new(0),
            deferred: RefCell::default(),
            module,
            name: String::new(),
            service,
            shared_worker,
            worklet: false,
            closing: Cell::new(false),
            started: Cell::new(false),
            failed: Cell::new(false),
            canvas_budget: Default::default(),
            video: None,
            csp: RefCell::default(),
            opaque: Default::default(),
            referrer: RefCell::new(ScriptReferrer::new(url)),
        });
        let host = WorkerHost { child: child.clone(), start: Instant::now(), fonts: None };
        let options = crate::WindowOptions { url: url.into(), content_type: "text/html".into(), charset: "UTF-8".into(), ..Default::default() };
        crate::Window::new_worker(Box::new(host), options, child, Vec::new()).expect("worker")
    }

    /// Ningun guion de carga tardia corre al crear un worker: lo que corriera entonces gastaria en
    /// cada uno y decidiria antes de saber que esta en un worker.
    #[test]
    fn un_worker_recien_creado_no_construye_lo_perezoso() {
        for (module, service, shared_worker) in [(false, false, false), (true, false, false), (false, false, true), (false, true, false)] {
            let mut w = fresh(module, service, shared_worker);
            assert_eq!(w.deferred_ran(), Vec::<String>::new(), "{module} {service} {shared_worker}");
            // Lo que la instalacion deja construido: un tope que solo puede bajar.
            let built = w.runtime().built_classes();
            assert!(built <= 74, "{built} clases: {module} {service} {shared_worker}");
            let names =
                "for (const o of [self, Object.getPrototypeOf(self)]) { Object.getOwnPropertyNames(o); for (const k in o) k in o; } 'URLPattern' in self";
            w.eval(names, "nombres.js").expect("enumerar");
            assert_eq!(w.runtime().built_classes(), built, "enumerar: {module} {service} {shared_worker}");
            let g = w.runtime().global_object();
            for name in ["CustomEvent", "DOMRect", "URLPattern", "WebSocket", "CryptoKey", "WebGLRenderingContext"] {
                assert!(w.runtime().unbuilt_class(g, name).is_some(), "{name}: {module} {service} {shared_worker}");
            }
        }
    }
}
