//! El `XMLHttpRequest` sincrono de la ventana: la peticion sale directa por el canal y el hilo de la
//! pagina espera su respuesta (ver `files::fetch`). Mientras, en el no corre nada de la pagina.

use crate::engine::FetchRequest;
use crate::files::{self, Answer, Ask};
use crate::page_ctx::{fetch_message, split_body};
use sillar_engine as e;
use sillar_protocol::{self as p, limits};
use std::time::Duration;

pub(super) fn fetch(at: (p::PageId, p::DocumentId), mut req: FetchRequest, limit: Duration, max: usize) -> sillar_webapi::BlockingResponse {
    let request = files::waited_request();
    // Un cuerpo grande sale detras, en trozos: los manda la propia espera.
    let (body, upload) = split_body(req.body.take());
    let announced = upload.as_ref().map(|b| (request, b.len() as u64));
    let message = fetch_message(at, request, req, (body, announced), true);
    response(files::fetch_now(Ask { at, request, message, upload, limit: limit.min(limits::MAX_SYNC_WINDOW_WAIT), max }))
}

fn response(a: Answer) -> sillar_webapi::BlockingResponse {
    sillar_webapi::BlockingResponse {
        head: a.head.as_ref().map(|h| e::response_head(&super::page::head(h))),
        body: a.body,
        ok: a.ok,
        timed_out: a.timed_out,
        blocked: a.blocked,
        timing: a.timing.map(|t| Box::new(super::page::web_timing(&t))),
        body_timing: a.body_timing.as_ref().map(super::page::web_body_timing),
    }
}
