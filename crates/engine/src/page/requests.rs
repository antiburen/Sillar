//! Peticiones del documento: escaner previo, precargas, lanzamiento y cola, respuestas,
//! cuerpos, integridad y tiempos de Resource Timing.

use super::{CspLists, Doc, Fetch, Preload, decode_css, perf_initiator, perf_key};
use crate::fonts::FontRequest;
use crate::host::*;
use crate::limits::*;
use crate::util::{self, trim};
use crate::view::allowed;
use sillar_css::MediaList;
use sillar_dom::NodeId;
use sillar_url::Url;

/// Lo que se guarda de una imagen de un documento en blanco para saber su tamano.
const MAX_BLANK_HEAD: usize = 1 << 20;
/// Cargas de documentos en blanco en vuelo a la vez: deja sitio a las de la pagina.
const MAX_BLANK_FETCHES: usize = MAX_FETCHES / 3;
/// Cargas de documentos en blanco que pueden esperar; las de mas fallan.
const MAX_BLANK_QUEUED: usize = 1 << 18;

impl Doc {
    pub(crate) fn request(&self, url: &str, destination: Destination, cross_origin: Option<&str>, policy: Option<&str>) -> FetchRequest {
        let (mode, credentials) = match cross_origin.map(|c| trim(c).to_ascii_lowercase()) {
            None => (RequestMode::NoCors, Credentials::Include),
            Some(c) if c == "use-credentials" => (RequestMode::Cors, Credentials::Include),
            Some(_) => (RequestMode::Cors, Credentials::SameOrigin),
        };
        FetchRequest {
            opaque_origin: false,
            url: url.to_string(),
            destination,
            mode,
            credentials,
            referrer_policy: policy.and_then(ReferrerPolicy::parse).or(self.policy),
            method: "GET".into(),
            headers: Vec::new(),
            body: None,
            files: Vec::new(),
            cache: CacheMode::Default,
            redirect: RedirectMode::Follow,
            keepalive: false,
            worker: 0,
            paced: false,
            priority: Priority::Auto,
            progress: false,
            referrer: None,
            integrity: String::new(),
        }
    }

    /// Mira por delante lo recibido mientras el parser espera a un script, y adelanta las
    /// peticiones de lo que encuentra.
    pub(crate) fn speculate(&mut self, host: &mut dyn Host, data: &[u8]) {
        let encoding = self.encoding;
        let Some(scanner) = &mut self.scanner else { return };
        scanner.encoding = encoding;
        let mut found = Vec::new();
        scanner.feed(data, &mut found);
        // Sin espera, el parser ya ha visto estos mismos bytes y pedido lo suyo.
        if self.blocked && !self.stopped && self.dom.scripted() {
            self.preload(host, found);
        }
    }

    /// Adelanta las peticiones de lo que encontro el escaner.
    fn preload(&mut self, host: &mut dyn Host, found: Vec<sillar_html::preload::Found>) {
        use sillar_html::preload::Found;
        for f in found {
            let mut nonce_of = String::new();
            let mut priority = Priority::Auto;
            let base = self.scan_base.as_ref().unwrap_or(&self.base);
            let (url, dest, cors) = match f {
                Found::Base(h) => {
                    if self.scan_base.is_none() && !self.base_set {
                        // Como el parser: decide el primero, tambien si la CSP (`base-uri`) lo niega.
                        let url = self.url.join(trim(&h)).ok().filter(|u| !matches!(u.scheme(), "data" | "javascript"));
                        self.scan_base = url.map(|u| if self.preload_base_allowed(&u) { u } else { self.base.clone() });
                    }
                    continue;
                }
                // Solo para decidir que se adelanta: la del documento la pone el parser al verla.
                Found::Csp(c) => {
                    for p in sillar_webapi::CspPolicy::parse_list(&c) {
                        if !self.scan_csp.iter().any(|q| q.text() == p.text()) {
                            self.scan_csp.push(p);
                        }
                    }
                    continue;
                }
                Found::Referrer(c) => {
                    self.scan_policy = ReferrerPolicy::parse(&c).or(self.scan_policy);
                    continue;
                }
                Found::Sheet { href, media, cors, nonce } => {
                    nonce_of = nonce;
                    if media.as_deref().is_some_and(|m| !MediaList::parse_str(m).matches(self.view.styles.device())) {
                        continue;
                    }
                    (self.join_in_doc_encoding(base, trim(&href)), Destination::Style, cors)
                }
                Found::Script { src, cors, nonce, priority: hint } => {
                    nonce_of = nonce;
                    priority = hint;
                    (self.join_in_doc_encoding(base, trim(&src)), Destination::Script, cors)
                }
                Found::Image { src, cors, priority: hint } => {
                    priority = hint;
                    (self.join_in_doc_encoding(base, trim(&src)), Destination::Image, cors)
                }
            };
            // En la codificacion del documento, como la pedira despues el parser.
            let Some(mut url) = url.filter(allowed).filter(|u| matches!(u.scheme(), "http" | "https")) else { continue };
            if dest == Destination::Image {
                url.set_fragment(None);
            }
            if self.preloads.len() >= MAX_PRELOADS || self.asked.contains(url.as_str()) || self.preloads.iter().any(|p| p.req.url == url.as_str()) {
                continue;
            }
            let mut req = self.request(url.as_str(), dest, cors.as_deref(), None);
            req.referrer_policy = self.scan_policy.or(req.referrer_policy);
            req.priority = priority;
            // Sale con las listas de la CSP que llevaria su elemento, para las redirecciones; lo
            // que la CSP negaria al elemento no se adelanta.
            let Some(lists) = self.preload_lists(dest, &url, &nonce_of) else { continue };
            let id = if lists.is_empty() { host.fetch(req.clone()) } else { host.fetch_csp(req.clone(), lists.clone()) };
            if let Some(t) = perf_initiator(dest) {
                let url = req.url.clone();
                self.js(move |w| w.resource_started(perf_key(id), &url, t));
            }
            self.preloads.push(Preload { req, lists, id, head: None, body: Vec::new(), done: None, linked: false, timing: None, body_timing: None });
        }
    }

    /// Cancela y olvida lo adelantado que nadie reclamo.
    pub(crate) fn drop_preloads(&mut self, host: &mut dyn Host) {
        for p in self.preloads.drain(..) {
            if p.done.is_none() {
                host.cancel_fetch(p.id);
            }
        }
    }

    /// Acabado el analisis, lo que adelanto el escaner y nadie pidio ya no lo pedira nadie. Lo de
    /// un `<link rel=preload>` se queda: lo usa un script cuando quiere.
    pub(crate) fn drop_scanned(&mut self, host: &mut dyn Host) {
        self.preloads.retain(|p| {
            if !p.linked && p.done.is_none() {
                host.cancel_fetch(p.id);
            }
            p.linked
        });
    }

    /// `<link rel=preload>`: lo pedido se queda para quien lo use (ver [`Doc::adopt`]), y si ya
    /// esta adelantado no se pide otra vez. `false` si no es de lo que alguien puede reclamar (los
    /// medios y los workers no salen por aqui) o ya no cabe: se pide y se tira.
    fn link_preload(&mut self, host: &mut dyn Host, req: &FetchRequest, csp: Option<&CspLists>, n: Option<NodeId>) -> bool {
        use Destination as D;
        let claimable = matches!(req.destination, D::Script | D::Style | D::Image | D::Font | D::Empty);
        if !claimable || !(req.url.starts_with("http:") || req.url.starts_with("https:")) {
            return false;
        }
        let lists = csp.cloned().unwrap_or_default();
        let found = self.preloads.iter().position(|p| claims(p, req, &lists));
        let i = match found {
            Some(i) => i,
            None => {
                if self.preloads.len() >= MAX_PRELOADS {
                    return false;
                }
                let id = if lists.is_empty() { host.fetch(req.clone()) } else { host.fetch_csp(req.clone(), lists.clone()) };
                let url = req.url.clone();
                self.js(move |w| w.resource_started(perf_key(id), &url, "link"));
                let req = req.clone();
                self.preloads.push(Preload { req, lists, id, head: None, body: Vec::new(), done: None, linked: true, timing: None, body_timing: None });
                self.preloads.len() - 1
            }
        };
        let p = &mut self.preloads[i];
        p.linked = true;
        let good = p.head.as_ref().is_some_and(ResponseHead::ok);
        match p.done {
            Some(done) => {
                self.counts.1 += 1;
                if let Some(n) = n.filter(|_| self.dom.scripted()) {
                    self.loads.push((n, done && good));
                }
            }
            None => self.preload_links.push((p.id, n, good)),
        }
        true
    }

    /// Acabo la peticion `id`: sus enlaces `rel=preload` se enteran, la haya reclamado alguien o no.
    fn preload_ended(&mut self, id: RequestId, ok: bool) -> bool {
        let mut told = false;
        let mut i = 0;
        while i < self.preload_links.len() {
            if self.preload_links[i].0 != id {
                i += 1;
                continue;
            }
            let (_, n, good) = self.preload_links.remove(i);
            told = true;
            self.counts.1 += 1;
            if self.dom.scripted() {
                self.js(move |w| w.resource_finished(perf_key(id), ok && good));
                if let Some(n) = n {
                    self.loads.push((n, ok && good));
                }
            }
        }
        told
    }

    /// Lo adelantado para `req`, si lo hay: pasa a ser la peticion de `what`.
    /// Reclama lo que se adelanto con la misma peticion. Solo si salio con las mismas listas de la
    /// CSP que llevaria `req` (`lists`): una precarga sin ellas (no sabia el nonce del elemento)
    /// pudo seguir redirecciones que el elemento no podria; entonces se pide de nuevo.
    fn adopt(&mut self, host: &mut dyn Host, req: &FetchRequest, lists: &[Vec<String>], what: Fetch) -> Result<(), Fetch> {
        let Some(i) = self.preloads.iter().position(|p| claims(p, req, lists)) else { return Err(what) };
        let p = self.preloads.swap_remove(i);
        if let Fetch::Script(sid, ..) = what
            && p.linked
        {
            self.js(move |w| w.resource_claimed(sid));
        }
        let blocking = self.blocks_render(&what);
        self.fetches.insert(p.id, what);
        if blocking {
            let id = p.id;
            self.js(move |w| w.resource_blocking(perf_key(id)));
        }
        if let Some(t) = p.timing {
            self.resource_timing(p.id, t);
        }
        if let Some(h) = &p.head {
            self.response(host, p.id, h);
        }
        if !p.body.is_empty() {
            self.body(p.id, &p.body);
        }
        if let Some(b) = p.body_timing {
            self.body_timing(p.id, b);
        }
        if let Some(ok) = p.done {
            self.end(host, p.id, ok);
        }
        Ok(())
    }

    /// Respuesta de una peticion adelantada que aun no reclama nadie. `false` si no es una.
    fn preload_event(&mut self, id: RequestId, head: Option<&ResponseHead>, data: Option<&[u8]>, end: Option<bool>) -> bool {
        let used: usize = self.preloads.iter().map(|p| p.body.len()).sum();
        let Some(p) = self.preloads.iter_mut().find(|p| p.id == id) else { return false };
        if let Some(h) = head {
            p.head = Some(h.clone());
        }
        if let Some(d) = data.filter(|_| !p.req.url.is_empty()) {
            if used + d.len() > MAX_PRELOAD_BYTES {
                // Sin sitio: se descarta y el elemento lo pedira de nuevo.
                p.req.url.clear();
                p.body = Vec::new();
            } else {
                p.body.extend_from_slice(d);
            }
        }
        if let Some(ok) = end {
            p.done = Some(ok);
        }
        true
    }

    /// Pide un recurso, o lo deja en cola si ya hay demasiados en curso. Lo que niega la CSP
    /// termina como un fallo de red, sin salir.
    pub(crate) fn start(&mut self, host: &mut dyn Host, req: FetchRequest, what: Fetch) {
        self.counts.0 += 1;
        // Las listas de la CSP con las que sale: las de un script las dio la ventana.
        let csp = match &what {
            Fetch::Script(sid, ..) => self.script_csp.remove(sid),
            _ => match self.resource_csp(host, &req, &what) {
                Ok(l) => l,
                Err(()) => {
                    let id = RequestId::MAX - self.counts.0;
                    self.fetches.insert(id, what);
                    return self.end(host, id, false);
                }
            },
        };
        self.launch(host, req, what, csp);
    }

    /// Lo que pide el documento en blanco de un marco, ya juzgado por su CSP: sale por el mismo
    /// sitio y con los mismos topes que lo de la pagina.
    pub(crate) fn blank_load(&mut self, host: &mut dyn Host, mut l: sillar_webapi::BlankLoad) {
        self.counts.0 += 1;
        // Los mismos esquemas que la pagina: `blob:`, solo para imagenes.
        let url = Url::parse(&l.url).ok().filter(|u| allowed(u) || (!l.style && u.scheme() == "blob"));
        let Some(mut url) = url else { return self.blank_refused(l.id) };
        url.set_fragment(None);
        l.url = url.as_str().into();
        // Lo que no sale de la maquina se resuelve en el acto; lo demas, por turnos.
        if matches!(url.scheme(), "data" | "blob") || self.blank_flying < MAX_BLANK_FETCHES {
            self.blank_launch(host, l);
        } else if self.blank_queue.len() < MAX_BLANK_QUEUED {
            self.blank_queue.push_back(l);
        } else {
            self.blank_refused(l.id);
        }
    }

    fn blank_refused(&mut self, id: u32) {
        self.counts.1 += 1;
        self.js(move |w| w.blank_done(id, false, None));
    }

    fn blank_launch(&mut self, host: &mut dyn Host, l: sillar_webapi::BlankLoad) {
        let destination = if l.style { Destination::Style } else { Destination::Image };
        let req = self.request(&l.url, destination, l.cors.as_deref(), l.referrer_policy.as_deref());
        if !req.url.starts_with("data:") && !req.url.starts_with("blob:") {
            self.blank_flying += 1;
        }
        let lists = (!l.csp.is_empty()).then_some(l.csp);
        self.launch(host, req, Fetch::Blank(l.id, l.style), lists);
    }

    /// Pide un recurso ya juzgado por la CSP (sale con `csp`, sus listas).
    fn launch(&mut self, host: &mut dyn Host, req: FetchRequest, what: Fetch, csp: Option<CspLists>) {
        if self.asked.len() < 4096 {
            self.asked.insert(req.url.as_str().into());
        }
        // Lo adelantado es de la pagina: no lo gasta el documento en blanco de un marco.
        let what = match what {
            Fetch::Blank(..) => what,
            Fetch::Preload(n, false) if self.link_preload(host, &req, csp.as_ref(), n) => return,
            what => match self.adopt(host, &req, csp.as_deref().unwrap_or(&[]), what) {
                Ok(()) => return,
                Err(what) => what,
            },
        };
        let blob = req.url.starts_with("blob:");
        if blob || req.url.starts_with("data:") {
            // No sale de la maquina: se resuelve aqui, sin pasar por el navegador.
            let id = RequestId::MAX - self.counts.0;
            self.fetches.insert(id, what);
            let found = if blob {
                self.dom.script().and_then(|s| s.window.resolve_blob_url(&req.url)).map(|(mime, bytes)| (mime, bytes.to_vec()))
            } else {
                util::data_url(&req.url)
            };
            match found {
                Some((mime, bytes)) => {
                    let headers = vec![("content-type".to_string(), mime.clone())];
                    let head =
                        ResponseHead { url: String::new(), status: 200, content_type: mime, headers, status_text: "OK".into(), ..ResponseHead::default() };
                    self.response(host, id, &head);
                    self.body(id, &bytes);
                    self.end(host, id, true);
                }
                None => self.end(host, id, false),
            }
            return;
        }
        if self.fetches.len() >= MAX_FETCHES {
            self.queue.push_back((req, what, csp));
            return;
        }
        // El icono tambien sale en Resource Timing, como `other` (como en Chrome).
        let initiator = match what {
            Fetch::Image(ref k) => Some(if self.view.css_images.contains(k) { "css" } else { "img" }),
            // La que importa otra hoja la pide el CSS.
            Fetch::Sheet(l) => Some(if self.loading.get(&l).is_some_and(|l| l.parent.is_some()) { "css" } else { "link" }),
            Fetch::Font(_) => Some("css"),
            Fetch::Sprite(_) | Fetch::Icon(_) => Some("other"),
            Fetch::Preload(..) => Some("link"),
            Fetch::Script(..) | Fetch::Blank(..) => None,
        };
        let url = req.url.clone();
        let id = match csp {
            Some(lists) => host.fetch_csp(req, lists),
            None => host.fetch(req),
        };
        let blocking = self.blocks_render(&what);
        self.fetches.insert(id, what);
        if let Some(t) = initiator {
            self.js(move |w| w.resource_started(perf_key(id), &url, t));
            if blocking {
                self.js(move |w| w.resource_blocking(perf_key(id)));
            }
        }
    }

    /// Es una hoja que retiene el pintado.
    fn blocks_render(&self, what: &Fetch) -> bool {
        matches!(what, Fetch::Sheet(l) if self.loading.get(l).is_some_and(|l| l.render_blocking))
    }

    pub(crate) fn cancel_all(&mut self, host: &mut dyn Host) {
        self.drop_preloads(host);
        self.preload_links.clear();
        let mut scripts = Vec::new();
        for (id, what) in self.fetches.drain() {
            if id < RequestId::MAX / 2 {
                host.cancel_fetch(id);
            }
            if let Fetch::Script(sid, ..) = what {
                scripts.push(sid);
            }
        }
        // Los scripts que esperaban esas respuestas las dan por fallidas.
        for sid in scripts {
            self.js(move |w| w.fetch_finished(sid, false));
        }
        self.counts.1 = self.counts.0;
        self.blank_queue.clear();
        self.blank_flying = 0;
        // Las de `keepalive` que aun esperaban sitio salen ya: si no, se perderian con la cola.
        for (req, _, csp) in self.queue.drain(..).filter(|q| q.0.keepalive) {
            host.fetch_keepalive(req, csp.unwrap_or_default());
        }
        self.buffers.clear();
        self.loading.clear();
        self.view.slots.iter_mut().for_each(|s| s.loading = false);
    }

    /// `window.stop()` o el boton de parar: lo que faltaba por cargar se abandona.
    pub(crate) fn stop_loading(&mut self, host: &mut dyn Host) {
        // El analisis lo dejo la ventana como estaba: no queda nada que leer del documento.
        if !self.parsed && self.dom.scripted() && !self.dom.parsing() {
            (self.parsed, self.finished, self.blocked, self.open_scripts) = (true, true, false, 0);
            self.held = None;
            (self.raw, self.scanner) = (None, None);
            self.doc_encoding();
        }
        self.stopped = true;
        self.refresh = None;
        self.abandon(host);
        self.report(host);
    }

    /// Las peticiones del documento que aun no acabaron fallan, con sus eventos.
    fn abandon(&mut self, host: &mut dyn Host) {
        self.drop_preloads(host);
        // Los enlaces que aun esperaban, con su `error`.
        for (_, n, _) in std::mem::take(&mut self.preload_links) {
            self.counts.1 += 1;
            if let Some(n) = n.filter(|_| self.dom.scripted()) {
                self.loads.push((n, false));
            }
        }
        self.blank_queue.clear();
        // Lo que esperaba turno no llega a salir, salvo lo que se pidio que saliera aun asi.
        for (req, what, csp) in std::mem::take(&mut self.queue) {
            if req.keepalive {
                host.fetch_keepalive(req, csp.unwrap_or_default());
            }
            self.counts.0 += 1;
            self.fetches.insert(RequestId::MAX - self.counts.0, what);
        }
        if self.fetches.is_empty() {
            return;
        }
        // Queda completo antes de que nada acabe: al vaciarse la lista no hay `load`.
        self.js(|w| w.stop_loads());
        let mut ids: Vec<RequestId> = self.fetches.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let script = match self.fetches.get(&id) {
                Some(&Fetch::Script(sid, ..)) => Some(sid),
                Some(_) => None,
                None => continue,
            };
            // Lo pedido con `keepalive` llega a su destino aunque la pagina ya no lo espere.
            if id < RequestId::MAX / 2 && !script.is_some_and(|sid| self.keepalive.remove(&sid)) {
                host.cancel_fetch(id);
            }
            self.buffers.remove(&id);
            match script {
                Some(sid) => {
                    self.fetches.remove(&id);
                    self.counts.1 += 1;
                    self.js(move |w| w.fetch_stopped(sid));
                }
                None => self.end(host, id, false),
            }
        }
        self.blank_flying = 0;
        self.resume(host);
    }

    /// Pasa a la ventana los tiempos de una peticion suya (de los scripts), con su identificador.
    /// Clave de una peticion en la linea de tiempo de la ventana: la de la ventana para sus
    /// peticiones (scripts, `fetch()`...), la del motor para las suyas.
    fn perf_key(&self, id: RequestId) -> u64 {
        match self.fetches.get(&id) {
            Some(Fetch::Script(sid, _, _)) => *sid,
            _ => perf_key(id),
        }
    }

    /// Tiempos de Resource Timing de una respuesta; si es de algo adelantado que nadie reclamo,
    /// esperan a que se reclame.
    pub(crate) fn resource_timing(&mut self, id: RequestId, t: sillar_webapi::ResourceTiming) {
        if !self.fetches.contains_key(&id)
            && let Some(p) = self.preloads.iter_mut().find(|p| p.id == id && !p.linked)
        {
            p.timing = Some(t);
            return;
        }
        let key = self.perf_key(id);
        self.js(move |w| w.resource_timing(key, &t));
    }

    /// Fin y tamanos del cuerpo de una respuesta (como [`Doc::resource_timing`]).
    pub(crate) fn body_timing(&mut self, id: RequestId, b: sillar_webapi::BodyTiming) {
        if !self.fetches.contains_key(&id)
            && let Some(p) = self.preloads.iter_mut().find(|p| p.id == id && !p.linked)
        {
            p.body_timing = Some(b);
            return;
        }
        let key = self.perf_key(id);
        self.js(move |w| w.body_timing(key, &b));
    }

    pub(crate) fn response(&mut self, _host: &mut dyn Host, id: RequestId, head: &ResponseHead) {
        if self.preload_links.iter().any(|l| l.0 == id) {
            let good = head.ok();
            self.preload_links.iter_mut().filter(|l| l.0 == id).for_each(|l| l.2 = good);
            let (status, opaque) = (head.status, head.opaque);
            self.js(move |w| w.resource_status(perf_key(id), status, opaque));
        }
        if !self.fetches.contains_key(&id) && self.preload_event(id, Some(head), None, None) {
            return;
        }
        if !matches!(self.fetches.get(&id), Some(Fetch::Script(..) | Fetch::Blank(..))) {
            let (status, opaque) = (head.status, head.opaque);
            self.js(move |w| w.resource_status(perf_key(id), status, opaque));
        }
        match self.fetches.get(&id) {
            // Con `integrity`, el script no ve nada hasta comprobar el cuerpo entero.
            Some(Fetch::Script(_, _, Some(_))) => {
                self.buffers.insert(id, (head.clone(), Vec::new()));
            }
            Some(Fetch::Script(sid, _, None)) => {
                let (sid, head) = (*sid, crate::script::response_head(head));
                self.js(move |w| w.fetch_response(sid, &head));
            }
            Some(Fetch::Image(key)) => {
                let mut images = self.view.shared.images.borrow_mut();
                images.set_opaque(key, head.opaque);
                if !reusable(head) {
                    images.set_single_use(key);
                }
                drop(images);
                self.buffers.insert(id, (head.clone(), Vec::new()));
            }
            Some(Fetch::Sheet(_) | Fetch::Icon(_) | Fetch::Sprite(_) | Fetch::Blank(..)) => {
                self.buffers.insert(id, (head.clone(), Vec::new()));
            }
            // Del cuerpo no se guarda nada: solo hace falta saber si la respuesta fue buena.
            Some(Fetch::Preload(..)) => {
                self.buffers.insert(id, (head.clone(), Vec::new()));
            }
            // De una fuente solo se recuerda la cabecera si la respuesta es un error.
            Some(Fetch::Font(_)) if !head.ok() => {
                self.buffers.insert(id, (head.clone(), Vec::new()));
            }
            Some(Fetch::Font(_)) => {}
            None => {}
        }
    }

    pub(crate) fn body(&mut self, id: RequestId, data: &[u8]) {
        if !self.fetches.contains_key(&id) && self.preload_event(id, None, Some(data), None) {
            return;
        }
        match self.fetches.get(&id) {
            Some(Fetch::Script(_, _, Some(_))) => {
                if let Some((_, b)) = self.buffers.get_mut(&id)
                    && b.len() + data.len() <= MAX_SCRIPT
                {
                    b.extend_from_slice(data);
                }
            }
            Some(Fetch::Script(sid, _, None)) => {
                let (sid, data) = (*sid, data.to_vec());
                self.js(move |w| w.fetch_data(sid, &data));
            }
            Some(Fetch::Sheet(_) | Fetch::Icon(_) | Fetch::Sprite(_)) => {
                if let Some((_, b)) = self.buffers.get_mut(&id)
                    && b.len() + data.len() <= MAX_SHEET
                {
                    b.extend_from_slice(data);
                }
            }
            Some(Fetch::Image(key)) => {
                // Con cualquier estado (ver `end`).
                let key = key.clone();
                if self.view.shared.images.borrow_mut().receive(&key, data) {
                    self.image_changed(&key);
                }
            }
            // De la imagen solo hace falta la cabecera, para su tamano: no se pinta.
            Some(Fetch::Blank(..)) => {
                if let Some((_, b)) = self.buffers.get_mut(&id) {
                    let room = MAX_BLANK_HEAD.saturating_sub(b.len());
                    b.extend_from_slice(&data[..data.len().min(room)]);
                }
            }
            Some(Fetch::Preload(..)) => {}
            Some(Fetch::Font(i)) if !self.buffers.contains_key(&id) => self.view.fonts.receive(*i, data),
            Some(Fetch::Font(_)) => {}
            None => {}
        }
    }

    pub(crate) fn end(&mut self, host: &mut dyn Host, id: RequestId, ok: bool) {
        let told = self.preload_ended(id, ok);
        if !self.fetches.contains_key(&id) && self.preload_event(id, None, None, Some(ok)) {
            if told {
                self.report(host);
            }
            return;
        }
        let Some(what) = self.fetches.remove(&id) else { return };
        if let Fetch::Script(sid, ..) = &what {
            self.keepalive.remove(sid);
        }
        self.counts.1 += 1;
        let network_blank = matches!(what, Fetch::Blank(..));
        let buffered = self.buffers.remove(&id);
        // El icono implicito que no llego a tener respuesta (el navegador no lo vuelve a pedir, o
        // la CSP no lo deja) no deja entrada en Resource Timing.
        if matches!(what, Fetch::Icon(_)) && self.icons.node.is_none() && buffered.is_none() {
            self.js(move |w| w.resource_claimed(perf_key(id)));
        } else if !matches!(what, Fetch::Script(..) | Fetch::Blank(..)) {
            self.js(move |w| w.resource_finished(perf_key(id), ok));
        }
        if let Fetch::Script(sid, _, integrity) = what {
            let mut ok = ok;
            if let Some((head, bytes)) = buffered {
                // Peticion con `integrity`: se entrega entera si el resumen coincide.
                ok = ok && self.integrity(host, integrity.as_deref(), &bytes, &head);
                if ok {
                    let head = crate::script::response_head(&head);
                    self.js(move |w| {
                        w.fetch_response(sid, &head);
                        w.fetch_data(sid, &bytes);
                    });
                } else {
                    host.warn("recurso rechazado: no cumple su atributo integrity", &head.url);
                }
            }
            self.js(move |w| w.fetch_finished(sid, ok));
            self.resume(host);
            self.next_queued(host);
            return self.report(host);
        }
        // Una imagen se pinta con el estado que venga (una de error con un 404, por ejemplo): para
        // ella basta con que el cuerpo llegara entero y se pueda decodificar.
        let arrived = ok;
        let ok = ok && buffered.as_ref().is_none_or(|b| b.0.ok());
        match what {
            Fetch::Script(..) => {}
            Fetch::Sheet(load) => {
                let (head, bytes) = buffered.unwrap_or_default();
                let quirks = self.dom.doc().quirks_mode == sillar_dom::QuirksMode::Quirks;
                let css = head.mime() == "text/css" || (quirks && !head.opaque && !head.url.is_empty());
                let trusted = self.loading.get(&load).is_none_or(|l| self.integrity(host, l.integrity.as_deref(), &bytes, &head));
                if ok && css && trusted {
                    if let Some(l) = self.loading.get_mut(&load)
                        && let Ok(u) = Url::parse(&head.url)
                    {
                        // Tras una redireccion, las URL relativas son respecto a la final.
                        l.url = u.as_str().into();
                    }
                    let env = self.doc_encoding();
                    let text = decode_css(&bytes, head.charset(), env);
                    self.parse_sheet(host, load, &text, head.opaque);
                } else {
                    if ok && !css {
                        host.warn("hoja de estilo rechazada: su tipo no es text/css", &head.url);
                    }
                    self.sheet_done(host, load, None);
                }
                self.resume(host);
            }
            Fetch::Image(key) => {
                let svg = buffered.as_ref().is_some_and(|b| b.0.mime() == "image/svg+xml");
                self.view.shared.images.borrow_mut().finish(&key, arrived, svg);
                self.image_changed(&key);
            }
            Fetch::Font(i) => {
                let now = self.now();
                if let Some(next) = self.view.fonts.finish(i, ok, now) {
                    self.view.want_fonts.push(next);
                }
                // Si era la ultima opcion, el texto que la esperaba ya se puede mostrar.
                self.view.canvas.stale = true;
            }
            Fetch::Sprite(url) => {
                if let Some((_, bytes)) = buffered.filter(|b| ok && b.0.ok()) {
                    self.view.shared.sprites.borrow_mut().receive(&url, &bytes);
                    self.view.canvas.forget_vectors();
                }
            }
            Fetch::Icon(url) => {
                let good = buffered.filter(|b| ok && b.0.ok()).map(|(head, bytes)| (head.mime(), bytes));
                self.icon_arrived(host, url, good.as_ref().map(|(mime, bytes)| (mime.as_str(), bytes.as_slice())));
            }
            Fetch::Blank(load, style) => {
                let answer = buffered.as_ref().filter(|_| ok || !style && arrived);
                let natural = answer.filter(|_| !style).and_then(|b| sillar_image::read_info(&b.1).ok()).map(|i| (i.width, i.height));
                let ok = answer.is_some_and(|b| match style {
                    true => b.0.mime() == "text/css",
                    false => natural.is_some() || b.0.mime() == "image/svg+xml",
                });
                self.js(move |w| w.blank_done(load, ok, natural));
            }
            Fetch::Preload(n, _) => {
                if let Some(n) = n.filter(|_| self.dom.scripted()) {
                    self.loads.push((n, ok));
                }
            }
        }
        self.next_queued(host);
        // Las de `data:` y `blob:` llevan un identificador local y no ocupan turno.
        if network_blank && id < RequestId::MAX / 2 {
            self.blank_flying = self.blank_flying.saturating_sub(1);
            while self.blank_flying < MAX_BLANK_FETCHES {
                let Some(l) = self.blank_queue.pop_front() else { break };
                self.blank_launch(host, l);
            }
        }
        self.report(host);
    }

    /// Lanza las peticiones que esperaban turno.
    pub(crate) fn next_queued(&mut self, host: &mut dyn Host) {
        while self.fetches.len() < MAX_FETCHES {
            let Some((req, what, csp)) = self.queue.pop_front() else { break };
            self.launch(host, req, what, csp);
        }
    }

    /// Comprueba el atributo `integrity` de una hoja o de un script.
    pub(crate) fn integrity(&self, host: &mut dyn Host, integrity: Option<&str>, bytes: &[u8], head: &ResponseHead) -> bool {
        let Some(list) = integrity.filter(|i| !trim(i).is_empty()) else { return true };
        if head.opaque || head.opaque_redirect {
            return false;
        }
        sillar_webapi::integrity_matches(list, |alg| {
            let alg = match alg {
                sillar_webapi::DigestAlgorithm::Sha256 => HashAlg::Sha256,
                sillar_webapi::DigestAlgorithm::Sha384 => HashAlg::Sha384,
                sillar_webapi::DigestAlgorithm::Sha512 => HashAlg::Sha512,
                _ => return None,
            };
            host.digest(alg, bytes)
        })
    }

    /// Lanza lo que la vista quiere cargar: imagenes y fuentes.
    pub(crate) fn start_wanted(&mut self, host: &mut dyn Host) {
        let cited = self.view.shared.sprites.borrow_mut().take_images();
        for key in cited {
            self.view.request_image(&key);
        }
        for (key, policy, priority) in std::mem::take(&mut self.view.want_images) {
            let (url, cors) = crate::images::key_request(&key);
            let req = FetchRequest { priority, ..self.request(url, Destination::Image, cors, policy.as_deref()) };
            self.start(host, req, Fetch::Image(key));
        }
        let sprites = self.view.shared.sprites.borrow_mut().take_wanted();
        for key in sprites {
            // Como los demas navegadores: solo del propio origen.
            if Url::parse(&key).is_ok_and(|u| u.origin().same_origin(&self.url.origin())) {
                let req = FetchRequest { mode: RequestMode::SameOrigin, ..self.request(&key, Destination::Image, None, None) };
                self.start(host, req, Fetch::Sprite(key));
            }
        }
        for FontRequest { face, url } in std::mem::take(&mut self.view.want_fonts) {
            match self.view.shared.resolve(&url) {
                Some(u) => {
                    let req = self.request(&u, Destination::Font, Some("anonymous"), None);
                    self.start(host, req, Fetch::Font(face));
                }
                None => {
                    let now = self.now();
                    if let Some(next) = self.view.fonts.finish(face, false, now) {
                        self.view.want_fonts.push(next);
                    }
                }
            }
        }
    }
}

/// Si la respuesta de una imagen deja conservarla cuando ya no la usa nadie. De una opaca el navegador solo
/// pasa si no (ver `filter_head`).
fn reusable(head: &ResponseHead) -> bool {
    !head.headers.iter().filter(|h| h.0.eq_ignore_ascii_case("cache-control")).flat_map(|h| h.1.split(',')).any(|directive| {
        let directive = directive.trim().to_ascii_lowercase();
        matches!(directive.as_str(), "no-store" | "no-cache" | "max-age=0")
    })
}

/// Lo adelantado `p` sirve para `req`, que saldria con las listas `lists`: misma URL, destino, modo
/// y credenciales, y una peticion que no pide nada suyo.
fn claims(p: &Preload, req: &FetchRequest, lists: &[Vec<String>]) -> bool {
    p.lists.as_slice() == lists
        && p.req.url == req.url
        && p.req.destination == req.destination
        && p.req.mode == req.mode
        && p.req.credentials == req.credentials
        && p.req.redirect == req.redirect
        && req.method == "GET"
        && req.body.is_none()
        && req.headers.is_empty()
        && req.referrer.is_none()
        && req.worker == 0
        && !req.keepalive
        && !matches!(req.cache, CacheMode::NoStore | CacheMode::Reload | CacheMode::OnlyIfCached)
}
