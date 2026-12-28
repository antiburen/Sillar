//! Usuario y contrasena (401 con `Basic`) para lo que pide una pagina: subrecursos y marcos del
//! mismo origen que el documento de arriba. La respuesta se aparta, sin hilo ni conexion, hasta
//! que el navegador conteste: entonces se repite la peticion o se entrega el 401.

use crate::frames::{Frame, FrameEv};
use crate::host::{HostMsg, PageEvent, Processes};
use crate::network::broker;
use crate::service_workers::Asker;
use sillar_net::{CredentialsMode, Login, Request, ResponseHead};
use sillar_protocol::{self as p, FrameId, PageId, RequestId, ToRenderer};
use sillar_url::{Origin, Url};
use std::sync::{Arc, Mutex};

/// Cuerpo de un 401 que se guarda mientras se pregunta.
const MAX_HELD: usize = 64 << 10;

/// Con que se sabe si una respuesta se aparta.
#[derive(Clone)]
pub(crate) struct Ask {
    /// El del documento de arriba: lo de otro origen no pregunta.
    top: Origin,
    /// Es la repeticion tras contestar a este `realm`.
    pub answered: Option<String>,
}

impl Ask {
    /// El `realm` que hay que preguntar por `head`. Solo lo que contesta un servidor.
    fn realm(&self, head: &ResponseHead) -> Option<String> {
        let asks = head.status == 401 && head.remote_addr.is_some() && head.url.origin().same_origin(&self.top);
        asks.then(|| sillar_net::basic_realm(&head.headers)).flatten()
    }

    pub(crate) fn hold(&self, head: &ResponseHead) -> Option<Box<Waiting>> {
        let realm = self.realm(head)?;
        Some(Box::new(Waiting { url: head.url.clone(), realm, messages: Vec::new(), size: 0 }))
    }
}

/// La respuesta apartada, tal como iba a llegar al renderer.
pub(crate) struct Waiting {
    url: Url,
    realm: String,
    messages: Vec<ToRenderer>,
    size: usize,
}

impl Waiting {
    /// `false` si el cuerpo ya no cabe.
    pub(crate) fn keep(&mut self, m: &ToRenderer) -> bool {
        if let ToRenderer::NetData { data, .. } = m {
            self.size += data.0.len();
            if self.size > MAX_HELD {
                return false;
            }
        }
        self.messages.push(m.clone());
        true
    }

    /// Lo que se entrega si no se contesta: con un cuerpo cortado, acaba en error.
    pub(crate) fn close(&mut self, page: PageId, request: RequestId) {
        if !matches!(self.messages.last(), Some(ToRenderer::NetEnd { .. })) {
            self.messages.push(ToRenderer::NetEnd { page, request, error: Some(p::NetErrorCode::Failed), body: None });
        }
    }
}

/// Como acabo el hilo de una peticion.
pub(crate) enum Outcome {
    Ended,
    /// El servidor acepto lo contestado a ese `realm`.
    Accepted(Url, String),
    Waiting(Box<Waiting>),
}

/// Lo que hace falta para repetir una peticion que puede preguntar.
pub(crate) struct Held {
    request: Request,
    asker: Asker,
    csp: Option<Arc<Mutex<Option<String>>>>,
    paced: bool,
    pub(crate) ask: Ask,
    waiting: Option<Box<Waiting>>,
}

impl Held {
    pub(crate) fn new(request: &Request, asker: Asker, csp: Option<Arc<Mutex<Option<String>>>>, paced: bool) -> Option<Box<Held>> {
        let top = request.top_level_origin.clone()?;
        // Un cuerpo grande, que se suelta segun sale, no se retiene por si hay que repetirlo.
        let small = matches!(request.body, sillar_net::Body::Empty | sillar_net::Body::Bytes(_));
        let asks = small && request.credentials != CredentialsMode::Omit && !request.headers.contains("authorization") && request.login.is_none();
        let ask = Ask { top, answered: None };
        asks.then(|| Box::new(Held { request: request.clone(), asker, csp, paced, ask, waiting: None }))
    }
}

/// Un marco que puede preguntar: su navegacion y, mientras pregunta, lo que ha llegado de ella.
pub(crate) struct FrameHeld {
    request: Request,
    ask: Ask,
    waiting: Option<(Url, String)>,
    events: Vec<FrameEv>,
    size: usize,
}

impl FrameHeld {
    pub(crate) fn new(request: &Request, top: Origin) -> Box<FrameHeld> {
        Box::new(FrameHeld { request: request.clone(), ask: Ask { top, answered: None }, waiting: None, events: Vec::new(), size: 0 })
    }
}

/// El usuario y la contrasena que `XMLHttpRequest.open` puso en la URL de una peticion al propio
/// origen salen de ella: se usan si el servidor los pide, y ni el ni un service worker los ven en
/// la direccion.
pub(crate) fn take_login(request: &mut Request, origin: &Origin) {
    let url = &mut request.url;
    if !url.has_credentials() || !origin.same_origin(&url.origin()) {
        return;
    }
    let decode = sillar_url::percent::percent_decode_str;
    request.login = Some(Login { user: decode(url.username()), password: decode(url.password()) });
    url.set_username("");
    url.set_password("");
}

impl Processes {
    /// Los ambitos (URL que pregunto y `realm`) por los que espera la pestana `top`.
    pub fn auth_waiting(&self, top: PageId) -> Vec<(Url, String)> {
        let mut all: Vec<(Url, String)> = Vec::new();
        let pages = self.pages.iter().filter(|(id, _)| self.top_of(**id) == top);
        let fetches = pages.flat_map(|(_, p)| p.fetches.values()).filter_map(|f| f.held.as_ref()?.waiting.as_ref()).map(|w| (&w.url, &w.realm));
        // Un marco que dejo de cargar ya no espera nada.
        let frames = self.frames.values().filter(|f| f.top == top && f.nav.is_some()).filter_map(|f| f.held.as_ref()?.waiting.as_ref()).map(|w| (&w.0, &w.1));
        for (url, realm) in fetches.chain(frames) {
            if !all.iter().any(|a| a.1 == *realm && a.0.origin() == url.origin()) {
                all.push((url.clone(), realm.clone()));
            }
        }
        all
    }

    /// Contesta a todo lo que la pestana `top` tiene esperando por `realm` en `origin`: con `retry`,
    /// se repite (las credenciales ya estan en su cliente); sin el, llega el 401.
    pub fn auth_answer(&mut self, top: PageId, origin: &Origin, realm: &str, retry: bool) {
        let same = |url: &Url, r: &str| r == realm && url.origin() == *origin;
        let pages = self.pages.iter().filter(|(id, _)| self.top_of(**id) == top);
        let fetches: Vec<(PageId, RequestId)> = pages
            .flat_map(|(id, p)| {
                let asking = p.fetches.iter().filter(|(_, f)| f.held.as_ref().and_then(|h| h.waiting.as_ref()).is_some_and(|w| same(&w.url, &w.realm)));
                asking.map(move |(r, _)| (*id, *r))
            })
            .collect();
        let asking = |f: &Frame| f.top == top && f.held.as_ref().and_then(|h| h.waiting.as_ref()).is_some_and(|w| same(&w.0, &w.1));
        let frames: Vec<FrameId> = self.frames.iter().filter(|(_, f)| asking(f)).map(|(id, _)| *id).collect();
        for (page, request) in fetches {
            match retry {
                true => self.retry_fetch(page, request),
                false => self.refuse_fetch(page, request),
            }
        }
        let mut out = Vec::new();
        for frame in frames {
            match retry {
                true => self.retry_frame(frame),
                false => self.refuse_frame(frame, &mut out),
            }
        }
        self.deferred.append(&mut out);
    }

    /// El hilo de una peticion acabo apartando su 401.
    pub(crate) fn fetch_waits(&mut self, page: PageId, request: RequestId, id: u64, waiting: Box<Waiting>, out: &mut Vec<PageEvent>) {
        let top = self.top_of(page);
        let Some(p) = self.pages.get_mut(&page) else { return };
        let client = p.net.client.clone();
        let Some(held) = p.fetches.get_mut(&request).filter(|f| f.id == id).and_then(|f| f.held.as_mut()) else { return };
        // Contestado mientras venia de camino: se repite sin volver a preguntar.
        let known = held.ask.answered.is_none() && client.has_login(&waiting.url, &waiting.realm);
        held.waiting = Some(waiting);
        match known {
            true => self.retry_fetch(page, request),
            false => out.push(PageEvent::Auth { page: top }),
        }
    }

    fn retry_fetch(&mut self, page: PageId, request: RequestId) {
        let id = self.keepalive.number();
        let Some(p) = self.pages.get(&page) else { return };
        let Some(h) = self.hosts.get(&p.host) else { return };
        let (chan, unread, client) = (h.chan.clone(), h.unread.clone(), p.net.client.clone());
        let Some(thread) = broker::ThreadSlot::take(&p.fetch_threads, &h.fetch_threads) else { return self.refuse_fetch(page, request) };
        let Some(held) = self.pages.get_mut(&page).and_then(|p| p.fetches.get_mut(&request)).and_then(|f| f.held.as_mut()) else { return };
        held.ask.answered = held.waiting.take().map(|w| w.realm);
        let (req, asker, csp, paced, ask) = (held.request.clone(), held.asker, held.csp.clone(), held.paced, held.ask.clone());
        let fetch = self.fetch_as(asker, &client, req);
        let pace = paced.then(|| broker::Pace::new(unread));
        let Some(f) = self.pages.get_mut(&page).and_then(|p| p.fetches.get_mut(&request)) else { return };
        (f.id, f.cancel, f.pace) = (id, fetch.canceller(), pace.clone());
        let (gone, inbox) = (f.gone.clone(), self.inbox.clone());
        let spawned = std::thread::Builder::new().name("sillar-fetch".into()).stack_size(256 << 10).spawn(move || {
            let _thread = thread;
            let outcome = broker::pump_parking(fetch, chan, (page, request), csp, None, None, &gone, pace, None, Some(ask), false, None);
            inbox.push(HostMsg::FetchDone { page, request, id, outcome });
        });
        if spawned.is_err() {
            self.refuse_fetch(page, request);
        }
    }

    /// Entrega el 401 apartado.
    fn refuse_fetch(&mut self, page: PageId, request: RequestId) {
        let Some(p) = self.pages.get_mut(&page) else { return };
        let host = p.host;
        let Some(f) = p.fetches.remove(&request) else { return };
        // Sin nada apartado (no hubo hilo para repetirla) acaba en error, no se queda esperando.
        let failed = || vec![ToRenderer::NetEnd { page, request, error: Some(p::NetErrorCode::Failed), body: None }];
        for m in f.held.and_then(|h| h.waiting).map_or_else(failed, |w| w.messages) {
            self.send(host, m);
        }
    }

    /// Lo que llega de la navegacion de un marco que puede preguntar. `None`: se aparta.
    pub(crate) fn hold_frame_event(&mut self, id: FrameId, ev: FrameEv, out: &mut Vec<PageEvent>) -> Option<FrameEv> {
        let Some(f) = self.frames.get_mut(&id) else { return Some(ev) };
        let (parent, top) = (f.parent, f.top);
        let Some(held) = f.held.as_mut() else { return Some(ev) };
        if held.waiting.is_some() {
            if let FrameEv::Data(d) = &ev {
                held.size += d.len();
                if held.size > MAX_HELD {
                    return None;
                }
            }
            held.events.push(ev);
            return None;
        }
        let FrameEv::Head(head) = &ev else { return Some(ev) };
        let Some(realm) = held.ask.realm(head) else {
            if let Some(realm) = &held.ask.answered
                && !matches!(head.status, 401 | 407)
            {
                out.push(PageEvent::AuthAccepted { page: top, url: head.url.clone(), realm: realm.clone() });
            }
            return Some(ev);
        };
        let (url, answered) = (head.url.clone(), held.ask.answered.is_some());
        held.waiting = Some((url.clone(), realm.clone()));
        held.events.push(ev);
        match !answered && self.pages.get(&parent).is_some_and(|p| p.net.client.has_login(&url, &realm)) {
            true => self.retry_frame(id),
            false => out.push(PageEvent::Auth { page: top }),
        }
        None
    }

    fn retry_frame(&mut self, id: FrameId) {
        let Some(f) = self.frames.get_mut(&id) else { return };
        let (parent, top) = (f.parent, f.top);
        if let Some((_, old)) = f.nav.take() {
            old.cancel();
        }
        let Some(held) = f.held.as_mut() else { return };
        held.ask.answered = held.waiting.take().map(|w| w.1);
        held.size = 0;
        held.events.clear();
        let request = held.request.clone();
        let Some(client) = self.pages.get(&parent).map(|p| p.net.client.clone()) else { return };
        self.fetch_frame(id, top, &client, request, None);
    }

    /// El marco ensena el 401 apartado.
    fn refuse_frame(&mut self, id: FrameId, out: &mut Vec<PageEvent>) {
        let Some(f) = self.frames.get_mut(&id) else { return };
        let (Some(held), Some(nav)) = (f.held.take(), f.nav.as_ref().map(|n| n.0)) else { return };
        for ev in held.events {
            self.on_frame_event(id, nav, ev, out);
        }
    }
}
