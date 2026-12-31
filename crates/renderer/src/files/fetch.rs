//! La espera del `XMLHttpRequest` sincrono de la ventana, como la de una lectura de archivo: el
//! hilo de la pagina manda la peticion y duerme aqui; el hilo que lee el canal le entrega lo de esa
//! peticion y nada mas, y todo lo demas sigue su camino, en su orden.
//!
//! Lo de una peticion que ya nadie espera se tira: nada crece cuando quien esperaba se fue.

use super::WAITED;
use sillar_protocol::{Bytes, DocumentId, PageId, RequestId, ToBrowser, ToRenderer, limits};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Lo que llego de la peticion.
#[derive(Default, Debug)]
pub(crate) struct Answer {
    pub head: Option<sillar_protocol::ResponseHead>,
    pub timing: Option<Box<sillar_protocol::ResourceTiming>>,
    pub body: Vec<u8>,
    pub body_timing: Option<sillar_protocol::BodyTiming>,
    /// Origen de la redireccion que la CSP no dejo seguir.
    pub blocked: Option<String>,
    /// Termino bien, con su cabecera y el cuerpo entero.
    pub ok: bool,
    /// Vencio el tope sin terminar.
    pub timed_out: bool,
}

/// Por que acaba una espera.
#[derive(Clone, Copy)]
enum End {
    /// Llego el final de la peticion, bien o mal.
    Done(bool),
    /// La pagina se paro o se congelo, o el cuerpo no cabe: ademas se cancela la peticion.
    Cancel,
    /// La pagina se cerro o tiene otro documento: el navegador ya solto lo suyo.
    Gone,
}

struct Wait {
    page: PageId,
    max: usize,
    answer: Answer,
    /// Bytes de la subida que el navegador admite y aun no salieron.
    credit: usize,
    end: Option<End>,
}

#[derive(Default)]
struct State {
    waits: HashMap<RequestId, Wait>,
    /// El documento mas nuevo de cada pagina (`DocumentId::MAX`: cerrada): uno anterior no espera.
    newest: HashMap<PageId, DocumentId>,
    closed: bool,
}

#[derive(Default)]
pub(crate) struct Waits {
    state: Mutex<State>,
    changed: Condvar,
}

/// La peticion que se va a esperar.
pub(crate) struct Ask {
    pub at: (PageId, DocumentId),
    pub request: RequestId,
    pub message: ToBrowser,
    /// Lo que no cupo en el mensaje: sale en trozos a medida que el navegador lo admite.
    pub upload: Option<Arc<[u8]>>,
    pub limit: Duration,
    /// Bytes de respuesta que se admiten.
    pub max: usize,
}

impl Waits {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Manda la peticion con `send` y espera a que termine, a que la pagina deje de esperar o a que
    /// venza el tope. Desde cualquier hilo menos el que lee el canal.
    pub fn wait(&self, ask: Ask, send: impl Fn(ToBrowser) -> bool) -> Answer {
        let Ask { at: (page, doc), request, message, upload, limit, max } = ask;
        {
            let mut s = self.lock();
            if s.closed || s.newest.get(&page).is_some_and(|&d| d > doc) {
                return Answer::default();
            }
            // Antes de pedirlo: la respuesta no puede llegar sin nadie apuntado.
            s.waits.insert(request, Wait { page, max, answer: Answer::default(), credit: 0, end: None });
        }
        if !send(message) {
            self.lock().waits.remove(&request);
            return Answer::default();
        }
        let cancel = || {
            let _ = send(ToBrowser::CancelFetch { page, request });
        };
        let deadline = Instant::now() + limit;
        let mut sent = 0;
        let mut s = self.lock();
        loop {
            let closed = s.closed;
            let Some(w) = s.waits.get_mut(&request) else { return Answer::default() };
            if let Some(end) = w.end {
                let Some(mut w) = s.waits.remove(&request) else { return Answer::default() };
                drop(s);
                w.answer.ok = matches!(end, End::Done(true)) && w.answer.head.is_some();
                if matches!(end, End::Cancel) {
                    cancel();
                }
                return w.answer;
            }
            let now = Instant::now();
            if closed || now >= deadline {
                s.waits.remove(&request);
                drop(s);
                if !closed {
                    cancel();
                }
                return Answer { timed_out: !closed, ..Answer::default() };
            }
            if let Some(body) = &upload
                && w.credit > 0
                && sent < body.len()
            {
                let n = w.credit.min(limits::MAX_DATA_CHUNK).min(body.len() - sent);
                w.credit -= n;
                // Fuera del cerrojo: el lector no espera a que el canal admita el trozo.
                drop(s);
                let data = Bytes(body[sent..sent + n].to_vec());
                if !send(ToBrowser::UploadChunk { page, request, offset: sent as u64, data }) {
                    self.lock().waits.remove(&request);
                    return Answer::default();
                }
                sent += n;
                s = self.lock();
                continue;
            }
            s = self.changed.wait_timeout(s, deadline - now).unwrap_or_else(|p| p.into_inner()).0;
        }
    }

    /// Lo llama el hilo lector con cada mensaje. Se queda con lo de las peticiones esperadas y
    /// devuelve los demas; los que dejan sin sentido una espera, la acaban y siguen.
    pub fn deliver(&self, m: ToRenderer) -> Option<ToRenderer> {
        use ToRenderer as T;
        let ours = |request: RequestId| request & WAITED != 0;
        match m {
            T::NetResponse { page, request, head, timing } if ours(request) => self.with(page, request, |w| {
                (w.answer.head, w.answer.timing) = (Some(head), Some(timing));
            }),
            T::NetData { page, request, data } if ours(request) => self.with(page, request, |w| {
                if data.0.len() > w.max - w.answer.body.len() {
                    w.answer.body = Vec::new();
                    w.end = Some(End::Cancel);
                } else {
                    w.answer.body.extend_from_slice(&data.0);
                }
            }),
            T::NetEnd { page, request, error, body } if ours(request) => self.with(page, request, |w| {
                w.answer.body_timing = body;
                w.end = Some(End::Done(error.is_none()));
            }),
            T::NetBlocked { page, request, blocked, .. } if ours(request) => self.with(page, request, |w| w.answer.blocked = Some(blocked)),
            T::UploadCredit { page, request, bytes } if ours(request) => self.with(page, request, |w| w.credit = w.credit.saturating_add(bytes as usize)),
            // Nadie pide el avance de estas subidas.
            T::UploadSent { request, .. } if ours(request) => None,
            T::LoadDocument { page, doc, .. } => {
                self.leave(page, Some(doc), End::Gone);
                Some(m)
            }
            T::ClosePage { page } => {
                self.leave(page, Some(DocumentId::MAX), End::Gone);
                Some(m)
            }
            T::Freeze { page } | T::Stop { page } => {
                self.leave(page, None, End::Cancel);
                Some(m)
            }
            m => Some(m),
        }
    }

    fn with(&self, page: PageId, request: RequestId, f: impl FnOnce(&mut Wait)) -> Option<ToRenderer> {
        if let Some(w) = self.lock().waits.get_mut(&request).filter(|w| w.page == page && w.end.is_none()) {
            f(w);
            self.changed.notify_all();
        }
        None
    }

    /// Las esperas de `page` acaban con `end`; con `newest`, sus documentos anteriores ya no esperan.
    fn leave(&self, page: PageId, newest: Option<DocumentId>, end: End) {
        let mut s = self.lock();
        if let Some(doc) = newest {
            s.newest.insert(page, doc);
        }
        for w in s.waits.values_mut().filter(|w| w.page == page && w.end.is_none()) {
            w.end = Some(end);
        }
        self.changed.notify_all();
    }

    /// El canal se corto.
    pub fn close(&self) {
        self.lock().closed = true;
        self.changed.notify_all();
    }

    #[cfg(test)]
    pub fn pending(&self) -> usize {
        self.lock().waits.len()
    }
}

#[cfg(test)]
mod tests;
