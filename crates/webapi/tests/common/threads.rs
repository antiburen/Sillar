//! Correr codigo en un worker dedicado, de modulo, compartido o de servicio y traer lo que da.

use super::*;
use sillar_idb::tlv::{Item, frame};
use sillar_webapi::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Una ventana con service workers.
pub fn page(url: &str) -> (Window, Rc<Shared>) {
    page_with(WindowOptions { url: url.into(), ..Default::default() })
}

/// La de [`page`] con otras opciones.
pub fn page_with(options: WindowOptions) -> (Window, Rc<Shared>) {
    let shared = Rc::new(Shared { seed: Cell::new(0x9e3779b97f4a7c15), service_workers: Cell::new(true), ..Default::default() });
    window_with_shared("<!DOCTYPE html><html><head></head><body></body></html>", options, shared)
}

/// Atiende la red de la pagina hasta que el hilo manda su volcado por `fetch`.
pub fn receive(w: &mut Window, sh: &Shared, script: &str) -> String {
    let end = Instant::now() + Duration::from_secs(60);
    let mut served = 0;
    loop {
        w.run_tasks(1000);
        let requests: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow()[served..].to_vec();
        served += requests.len();
        for (id, r) in requests {
            if r.url.ends_with("/volcado") {
                return String::from_utf8(r.body.as_deref().unwrap_or_default().to_vec()).expect("texto");
            }
            let head = ResponseHead {
                url: r.url.clone(),
                status: 200,
                status_text: "OK".into(),
                headers: vec![("Content-Type".into(), "text/javascript".into())],
                response_type: "basic".into(),
                redirected: false,
            };
            w.fetch_response(id, &head);
            w.fetch_data(id, script.as_bytes());
            w.fetch_finished(id, true);
        }
        assert!(Instant::now() < end, "el hilo no responde; consola: {:?}", sh.console.borrow());
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[derive(Clone, Copy)]
pub enum Thread {
    Dedicated,
    Module,
    Shared,
    Service,
}

/// Lo que da la expresion `code` en un hilo de esa clase, tras ejecutar `before`.
pub fn in_thread(kind: Thread, before: &str, code: &str) -> String {
    let (mut w, sh) = page("https://example.test/dir/page.html");
    let url = "https://example.test/dir/w.js";
    let script = format!("{before}\nPromise.resolve({code}).then(texto => fetch('/volcado', {{ method: 'POST', body: texto }}));");
    match kind {
        Thread::Dedicated => {
            js(&mut w, "new Worker('w.js');");
        }
        Thread::Module => {
            js(&mut w, "new Worker('w.js', { type: 'module' });");
        }
        Thread::Shared => w.start_shared_worker(url, "n", false, "same-origin", None),
        Thread::Service => {
            let version = || Item::List(vec![Item::Num(1.0), Item::str(url), Item::Num(0.0)]);
            let registration = Item::List(vec![Item::Num(1.0), Item::str("https://example.test/dir/"), Item::Num(0.0), Item::Null, Item::Null, version()]);
            let mut start = Vec::new();
            // `sillar_sw::op::START`.
            frame(&Item::List(vec![Item::Num(370.0), registration, version()]), &mut start);
            w.start_service_worker(url, false, start);
        }
    }
    receive(&mut w, &sh, &script)
}
