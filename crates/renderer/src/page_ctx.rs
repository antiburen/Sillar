//! Estado de una pagina que ve su motor ([`PageCtx`], su [`EngineHost`]): lo que sale hacia el
//! navegador y lo que queda por hacer con ella.

use crate::engine::{self, EngineHost, FetchRequest, NavigationRequest};
use crate::{clipboard, devices, passkeys};
use sillar_engine::host::Clipboard;
use sillar_protocol::{
    Bytes, ConsoleLevel, ContextMenuInfo, Credentials, Cursor, DocumentId, LoadState, MediaCommand, MediaCors, PageId, PermissionKind, PlayerId, Rect,
    RequestId, StorageOp, ToBrowser, limits,
};
use sillar_text::FontDb;
use std::collections::HashMap;
use std::sync::Arc;

/// Un cuerpo que sale en trozos.
pub(crate) struct Upload {
    body: Arc<[u8]>,
    sent: usize,
}

/// Estado del motor visible para el [`EngineHost`]: mensajes salientes y dano.
pub(crate) struct PageCtx {
    pub(crate) id: PageId,
    pub(crate) doc: DocumentId,
    pub(crate) fonts: Arc<FontDb>,
    pub(crate) out: Vec<ToBrowser>,
    /// Hay algo nuevo que grabar.
    pub(crate) dirty: bool,
    pub(crate) raf: bool,
    pub(crate) next_id: u32,
    /// Marcos que pasaron a pantalla completa: el navegador lo sabe cuando ya esten pintados.
    pub(crate) frame_acks: Vec<u32>,
    /// Pixeles de la imagen del portapapeles que esta llegando.
    pub(crate) pixels: Vec<u8>,
    /// Cuerpos grandes que el navegador aun no tiene enteros (ver `ToBrowser::UploadChunk`).
    pub(crate) uploads: HashMap<RequestId, Upload>,
    /// Las memorias de fotogramas de los `VideoDecoder` del documento.
    pub(crate) codecs: crate::codecs::Codecs,
    /// El documento ha pedido irse desde la ultima vez que se miro.
    pub(crate) navigated: bool,
    /// Se va o se esconde: falta que los marcos cuenten lo escrito (`report_left_behind`).
    pub(crate) leaving: bool,
    /// El documento que ya disparo `load`; 0 ninguno.
    pub(crate) loaded: DocumentId,
    /// El ultimo titulo del documento.
    pub(crate) title: String,
}

impl PageCtx {
    #[cfg(test)]
    pub(crate) fn for_test(id: PageId, doc: DocumentId, fonts: Arc<FontDb>) -> PageCtx {
        PageCtx {
            id,
            doc,
            fonts,
            out: Vec::new(),
            dirty: true,
            raf: false,
            next_id: 0,
            frame_acks: Vec::new(),
            pixels: Vec::new(),
            uploads: HashMap::new(),
            codecs: Default::default(),
            navigated: false,
            leaving: false,
            loaded: 0,
            title: String::new(),
        }
    }

    fn id(&mut self) -> u32 {
        // Sin el bit alto: esos numeros son de las peticiones que un hilo espera (`files`).
        self.next_id = (self.next_id.wrapping_add(1) & (u32::MAX >> 1)).max(1);
        self.next_id
    }

    /// Lo que va del cuerpo de la peticion `request` dentro de su mensaje y, si no cabe, el
    /// anuncio de que sale detras, a medida que el navegador lo admita.
    fn body(&mut self, request: RequestId, body: Option<Arc<[u8]>>) -> (Option<Bytes>, Option<(RequestId, u64)>) {
        let (inline, later) = split_body(body);
        let upload = later.map(|body| {
            let length = body.len() as u64;
            self.uploads.insert(request, Upload { body, sent: 0 });
            (request, length)
        });
        (inline, upload)
    }

    /// Los bytes de la fuente `blob:` del reproductor `player`, como el cuerpo de una peticion.
    /// Sin ellos (la URL no es de un `Blob`, o no caben en una subida) el navegador lo da por fallido.
    fn media_blob(&mut self, player: u32, blob: Option<(String, sillar_webapi::BlobBytes)>) {
        let fits = |b: &(Arc<[u8]>, Vec<_>)| b.0.len() as u64 <= limits::MAX_UPLOAD_BODY && b.1.len() <= limits::MAX_CHOSEN_FILES;
        let blob = blob.map(|(ty, b)| (ty, b.body())).filter(|(_, b)| fits(b));
        let (ty, bytes, files) = match blob {
            Some((ty, (bytes, files))) => {
                let ty = if ty.len() > 256 || ty.chars().any(char::is_control) { String::new() } else { ty };
                (Some(ty), Some(bytes), crate::translate::spans(&files))
            }
            None => (None, None, Vec::new()),
        };
        let request = self.id();
        let (body, upload) = self.body(request, bytes);
        self.out.push(ToBrowser::MediaBlob { page: self.id, doc: self.doc, player, ty, body, upload, files });
    }

    /// El navegador admite `bytes` mas de una subida; 0: no la quiere.
    pub(crate) fn upload_credit(&mut self, request: RequestId, bytes: u32) {
        let page = self.id;
        let Some(u) = self.uploads.get_mut(&request) else {
            // Ya abandonada: que lo sepa.
            if bytes > 0 {
                self.out.push(ToBrowser::CancelFetch { page, request });
            }
            return;
        };
        let mut left = bytes as usize;
        while left > 0 && u.sent < u.body.len() {
            let n = left.min(limits::MAX_DATA_CHUNK).min(u.body.len() - u.sent);
            let data = Bytes(u.body[u.sent..u.sent + n].to_vec());
            self.out.push(ToBrowser::UploadChunk { page, request, offset: u.sent as u64, data });
            u.sent += n;
            left -= n;
        }
        if bytes == 0 || u.sent == u.body.len() {
            self.uploads.remove(&request);
        }
    }

    fn send_fetch(&mut self, req: FetchRequest) -> RequestId {
        let request = self.id();
        let mut req = req;
        let (body, upload) = self.body(request, req.body.take());
        self.out.push(fetch_message((self.id, self.doc), request, req, (body, upload), false));
        request
    }
}

/// Lo que va del cuerpo dentro de su mensaje y lo que, por no caber, sale detras en trozos.
pub(crate) fn split_body(body: Option<Arc<[u8]>>) -> (Option<Bytes>, Option<Arc<[u8]>>) {
    match body {
        Some(body) if body.len() > limits::MAX_INLINE_BODY => (None, Some(body)),
        body => (body.map(|b| Bytes(b.to_vec())), None),
    }
}

/// El `Fetch` de `req`, con su cuerpo aparte (ver [`split_body`]).
pub(crate) fn fetch_message(
    (page, doc): (PageId, DocumentId),
    request: RequestId,
    req: FetchRequest,
    (body, upload): (Option<Bytes>, Option<(RequestId, u64)>),
    window_sync: bool,
) -> ToBrowser {
    ToBrowser::Fetch {
        opaque_origin: req.opaque_origin,
        page,
        doc,
        request,
        url: req.url,
        method: req.method,
        headers: req.headers,
        body,
        upload,
        files: req.files,
        progress: req.progress,
        destination: req.destination,
        mode: req.mode,
        credentials: req.credentials,
        cache: req.cache,
        redirect: req.redirect,
        referrer_policy: req.referrer_policy,
        referrer: req.referrer,
        integrity: req.integrity,
        keepalive: req.keepalive,
        // Dentro de los topes del mensaje: sin las fuentes que no caben (mas estricto); con mas
        // politicas de las que caben, una lista vacia, que lo niega todo.
        csp_src: csp_within_limits(req.csp_src),
        worker: req.worker,
        paced: req.paced,
        priority: req.priority,
        window_sync,
    }
}

impl PageCtx {
    /// El navegador dio a este documento un agente que no puede ser el suyo.
    pub(crate) fn warn_agent(&mut self) {
        self.console(ConsoleLevel::Warning, "The document does not match the agent it was given; it runs on its own.", "", 0);
    }
}

impl EngineHost for PageCtx {
    fn page(&self) -> PageId {
        self.id
    }
    fn document(&self) -> DocumentId {
        self.doc
    }
    fn fonts(&self) -> &Arc<FontDb> {
        &self.fonts
    }
    fn fetch(&mut self, req: FetchRequest) -> RequestId {
        self.send_fetch(req)
    }
    fn fetch_keepalive(&mut self, req: FetchRequest) {
        self.send_fetch(FetchRequest { keepalive: true, ..req });
    }
    fn before_unload_listeners(&mut self, any: bool) {
        // Delante de lo que el mismo documento haya pedido para irse: el navegador pregunta solo si
        // ya sabe que hay oyentes.
        let doc = self.doc;
        let leaves = |m: &ToBrowser| match m {
            ToBrowser::Navigate { doc: d, .. }
            | ToBrowser::NavigateFrame { doc: d, .. }
            | ToBrowser::Reload { doc: d, .. }
            | ToBrowser::HistoryGo { doc: d, .. }
            | ToBrowser::Window { doc: d, .. } => *d == doc,
            _ => false,
        };
        let at = self.out.iter().position(leaves).unwrap_or(self.out.len());
        self.out.insert(at, ToBrowser::BeforeUnloadListeners { page: self.id, doc, any });
    }
    fn cancel_fetch(&mut self, id: RequestId) {
        self.uploads.remove(&id);
        self.out.push(ToBrowser::CancelFetch { page: self.id, request: id });
    }
    fn net_read(&mut self, id: RequestId, bytes: usize) {
        let bytes = u32::try_from(bytes).unwrap_or(u32::MAX);
        self.out.push(ToBrowser::NetRead { page: self.id, request: id, bytes });
    }
    fn preconnect(&mut self, url: &str, dns_only: bool, anonymous: bool) {
        self.out.push(ToBrowser::Preconnect { page: self.id, doc: self.doc, url: url.into(), dns_only, anonymous });
    }
    fn ws_open(&mut self, socket: u32, (worker, opaque_origin): (u32, bool), url: &str, protocols: Vec<String>) {
        self.out.push(ToBrowser::WsOpen { page: self.id, doc: self.doc, socket, worker, url: url.into(), protocols, opaque_origin });
    }
    fn ws_send(&mut self, socket: u32, binary: bool, data: Vec<u8>) {
        // `send` no admite mas de lo que el protocolo deja mandar (`limits::MAX_WS_SEND`).
        self.out.push(ToBrowser::WsSend { page: self.id, doc: self.doc, socket, binary, data: Bytes(data) });
    }
    fn ws_close(&mut self, socket: u32, code: Option<u16>, reason: &str) {
        self.out.push(ToBrowser::WsClose { page: self.id, doc: self.doc, socket, code, reason: reason.into() });
    }
    fn ws_abort(&mut self, socket: u32) {
        self.out.push(ToBrowser::WsAbort { page: self.id, doc: self.doc, socket });
    }
    fn set_title(&mut self, title: &str) {
        let mut t: String = title.chars().filter(|c| !c.is_control()).collect();
        if t.len() > limits::MAX_TITLE {
            let mut end = limits::MAX_TITLE;
            while !t.is_char_boundary(end) {
                end -= 1;
            }
            t.truncate(end);
        }
        self.title.clone_from(&t);
        self.out.push(ToBrowser::TitleChanged { page: self.id, doc: self.doc, title: t });
    }
    fn set_favicon(&mut self, width: u32, height: u32, rgba: Vec<u8>) {
        self.out.push(ToBrowser::FaviconChanged { page: self.id, doc: self.doc, width, height, rgba: Bytes(rgba) });
    }
    fn start_drag(&mut self, offer: sillar_drag::Offer) {
        self.out.push(ToBrowser::Drag { page: self.id, doc: self.doc, ask: crate::drag::start(offer) });
    }
    fn set_cursor(&mut self, cursor: Cursor) {
        self.out.push(ToBrowser::CursorChanged { page: self.id, cursor });
    }
    fn set_hover_link(&mut self, url: Option<&str>) {
        self.out.push(ToBrowser::HoverLink { page: self.id, doc: self.doc, url: url.map(str::to_string) });
    }
    fn set_hover_title(&mut self, text: Option<&str>) {
        self.out.push(ToBrowser::HoverTitle { page: self.id, doc: self.doc, text: text.map(str::to_string) });
    }
    fn take_navigated(&mut self) -> bool {
        std::mem::take(&mut self.navigated)
    }
    fn navigate(&mut self, req: NavigationRequest) {
        (self.navigated, self.leaving) = (true, true);
        let id = self.id();
        let (body, upload) = self.body(id, req.body.map(Arc::from));
        self.out.push(ToBrowser::Navigate {
            page: self.id,
            doc: self.doc,
            url: req.url,
            method: req.method,
            body,
            upload,
            files: req.files,
            content_type: req.content_type,
            disposition: req.disposition,
            user_gesture: req.user_gesture,
            replace: req.replace,
            form: req.form,
            referrer_policy: req.referrer_policy,
        });
    }
    fn context_menu(&mut self, info: ContextMenuInfo) {
        self.out.push(ToBrowser::ContextMenu { page: self.id, doc: self.doc, info });
    }
    fn load_state(&mut self, state: LoadState, progress: f32) {
        if state == LoadState::Complete {
            self.loaded = self.doc;
        }
        self.out.push(ToBrowser::LoadStateChanged { page: self.id, doc: self.doc, state, progress: progress.clamp(0.0, 1.0) });
    }
    fn find_result(&mut self, find_id: u32, matches: u32, active: u32, final_update: bool) {
        self.out.push(ToBrowser::FindResult { page: self.id, find_id, matches, active: active.min(matches), final_update });
    }
    fn set_cookie(&mut self, line: &str) {
        self.out.push(ToBrowser::SetCookie { page: self.id, doc: self.doc, line: line.into() });
    }
    fn storage(&mut self, request: RequestId, op: StorageOp) {
        self.out.push(ToBrowser::Storage { page: self.id, doc: self.doc, request, op });
    }
    fn session_storage(&mut self, request: RequestId, op: StorageOp) {
        self.out.push(ToBrowser::SessionStorage { page: self.id, doc: self.doc, request, op });
    }
    fn console(&mut self, level: ConsoleLevel, message: &str, source: &str, line: u32) {
        self.out.push(ToBrowser::Console { page: self.id, doc: self.doc, level, message: message.into(), source: source.into(), line });
    }
    fn request_permission(&mut self, kind: PermissionKind) -> RequestId {
        let request = self.id();
        self.out.push(ToBrowser::PermissionRequest { page: self.id, doc: self.doc, request, kind });
        request
    }
    fn clipboard_write(&mut self, command_id: u32, request: u32, data: Clipboard) {
        clipboard::send(&mut self.out, self.id, self.doc, command_id, request, data);
    }
    fn clipboard_read(&mut self, request: u32, image: bool) {
        self.out.push(ToBrowser::ClipboardRead { page: self.id, doc: self.doc, request, image });
    }
    fn scroll_position(&mut self, x: f32, y: f32) {
        self.out.push(ToBrowser::ScrollPosition { page: self.id, doc: self.doc, x, y });
    }
    fn form_state(&mut self, state: &sillar_protocol::FormState) {
        self.out.push(ToBrowser::FormState { page: self.id, doc: self.doc, state: Box::new(state.clone()) });
    }
    fn same_document_navigation(&mut self, update: &sillar_webapi::HistoryUpdate) {
        let state = |b: &[u8]| sillar_protocol::Bytes(b.to_vec());
        self.out.push(ToBrowser::SameDocumentNavigation {
            page: self.id,
            doc: self.doc,
            url: update.url.clone(),
            replace: update.replace,
            key: update.key.clone(),
            id: update.id.clone(),
            state: state(&update.state),
            history_state: state(&update.history_state),
        });
    }
    fn history_command(&mut self, command: sillar_webapi::HistoryCommand) {
        use sillar_webapi::HistoryCommand as C;
        let (page, doc) = (self.id, self.doc);
        self.out.push(match command {
            C::Traverse { key } => ToBrowser::HistoryTraverse { page, doc, key },
            C::CancelTraverse { key } => ToBrowser::HistoryTraverseCanceled { page, doc, key },
            C::Stop => ToBrowser::HistoryStop { page, doc, frame: 0 },
            C::StopFrame { frame } => ToBrowser::HistoryStop { page, doc, frame },
            C::NavigationState { state } => ToBrowser::HistoryNavigationState { page, doc, state: sillar_protocol::Bytes(state) },
            // La vista la mueve el motor, y el recorrido aplazado ya lo sabe el navegador.
            C::Scroll(_) | C::Traversed { .. } => return,
        });
    }
    fn text_input_state(&mut self, editable: bool, password: bool, purpose: u8, caret: Rect, around: Option<(String, usize, usize)>) {
        let around = around.map(|(text, cursor, anchor)| sillar_protocol::SurroundingText { text, cursor: cursor as u32, anchor: anchor as u32 });
        self.out.push(ToBrowser::TextInputState { page: self.id, editable, password, purpose, caret, around });
    }
    fn autofill_focus(&mut self, field: Option<sillar_protocol::autofill::AutofillField>) {
        self.out.push(ToBrowser::AutofillFocus { page: self.id, doc: self.doc, field });
    }
    fn form_submitted(&mut self, form: sillar_protocol::autofill::SubmittedForm) {
        self.out.push(ToBrowser::FormSubmitted { page: self.id, doc: self.doc, form });
    }
    fn invalidate(&mut self, _rect: Option<Rect>) {
        // Que zonas cambian lo averigua el compositor al comparar.
        self.dirty = true;
    }
    fn request_animation_frame(&mut self) {
        self.raf = true;
    }
    fn save_document(&mut self) {
        self.out.push(ToBrowser::SaveDocument { page: self.id, doc: self.doc });
    }
    fn history_go(&mut self, delta: i32) {
        self.out.push(ToBrowser::HistoryGo { page: self.id, doc: self.doc, delta: delta.clamp(-1000, 1000) });
    }
    fn reload(&mut self) {
        self.out.push(ToBrowser::Reload { page: self.id, doc: self.doc });
    }
    fn frame_navigate(&mut self, frame: u32, req: engine::FrameNavigation) {
        let engine::FrameNavigation { url, srcdoc, name, sandbox, referrer_policy, replace, look, allow, allowfullscreen, parsed } = req;
        let (page, doc) = (self.id, self.doc);
        self.out.push(ToBrowser::FrameNavigate {
            page,
            doc,
            frame,
            url,
            srcdoc,
            name,
            sandbox,
            referrer_policy,
            replace,
            look,
            allow,
            allowfullscreen,
            parsed,
        });
    }
    fn meta_policy(&mut self, policy: &str) {
        // Una que no cabe no se pierde: el navegador lo niega todo.
        let policy = if policy.len() > limits::MAX_META_CSP { sillar_webapi::CSP_DENY_ALL } else { policy };
        self.out.push(ToBrowser::MetaPolicy { page: self.id, doc: self.doc, policy: policy.to_string() });
    }
    fn document_base(&mut self, url: &str) {
        self.out.push(ToBrowser::DocumentBase { page: self.id, doc: self.doc, url: url.to_string() });
    }
    fn frame_sandbox(&mut self, frame: u32, sandbox: u32) {
        self.out.push(ToBrowser::FrameSandbox { page: self.id, doc: self.doc, frame, sandbox });
    }
    fn frame_detach(&mut self, frame: u32) {
        self.out.push(ToBrowser::FrameDetach { page: self.id, doc: self.doc, frame });
    }
    fn frame_rendered(&mut self, frame: u32, rendered: bool) {
        self.out.push(ToBrowser::FrameRendered { page: self.id, doc: self.doc, frame, rendered });
    }
    fn visibility_wanted(&mut self, wanted: u8) {
        self.out.push(ToBrowser::VisibilityWanted { page: self.id, doc: self.doc, wanted });
    }
    fn frame_sight(&mut self, frame: u32, given: Option<sillar_protocol::Rect>, place: Option<sillar_protocol::Place>) {
        self.out.push(ToBrowser::FrameSight { page: self.id, doc: self.doc, frame, given, place });
    }
    fn port_message(&mut self, port: u64, data: Vec<u8>, ports: Vec<(u64, u64)>) {
        self.out.push(ToBrowser::PortMessage { page: self.id, doc: self.doc, port, data: Bytes(data), ports });
    }
    fn port_close(&mut self, port: u64) {
        self.out.push(ToBrowser::PortClose { page: self.id, doc: self.doc, port });
    }
    fn idb(&mut self, ctx: u32, data: Vec<u8>) {
        for c in data.chunks(limits::MAX_IDB_CHUNK) {
            self.out.push(ToBrowser::Idb { page: self.id, doc: self.doc, ctx, data: Bytes(c.to_vec()) });
        }
    }
    fn cache(&mut self, ctx: u32, data: Vec<u8>) {
        for c in data.chunks(limits::MAX_CACHE_CHUNK) {
            self.out.push(ToBrowser::Cache { page: self.id, doc: self.doc, ctx, data: Bytes(c.to_vec()) });
        }
    }
    fn shared_worker(&mut self, r: sillar_webapi::SharedWorkerRequest) {
        let credentials = match r.credentials.as_str() {
            "omit" => Credentials::Omit,
            "include" => Credentials::Include,
            _ => Credentials::SameOrigin,
        };
        self.out.push(ToBrowser::SharedWorker {
            page: self.id,
            doc: self.doc,
            id: r.id,
            url: r.url,
            name: r.name,
            module: r.module,
            credentials,
            port: r.port,
            peer: r.peer,
            csp_src: r.csp_src,
            source: r.source.map(Bytes),
        });
    }
    fn shared_worker_closed(&mut self, failed: bool) {
        self.out.push(ToBrowser::SharedWorkerClosed { page: self.id, doc: self.doc, failed });
    }
    fn service_worker(&mut self, ctx: u32, data: Vec<u8>) {
        for c in data.chunks(limits::MAX_SW_CHUNK) {
            self.out.push(ToBrowser::ServiceWorker { page: self.id, doc: self.doc, ctx, data: Bytes(c.to_vec()) });
        }
    }
    fn capture(&mut self, op: sillar_webapi::capture::CaptureOp) {
        self.out.push(ToBrowser::Capture { page: self.id, doc: self.doc, op: crate::capture::to_browser(op) });
    }
    fn device(&mut self, op: sillar_webapi::devices::DeviceOp) {
        self.out.push(ToBrowser::Device { page: self.id, doc: self.doc, op: devices::to_browser(op) });
    }
    fn codec(&mut self, decoder: u32, op: sillar_webapi::codecs::CodecOp) {
        self.codecs.send((self.id, self.doc), decoder, op, &mut self.out);
    }
    fn credentials(&mut self, op: sillar_webapi::credentials::CredentialsOp) {
        if let Some(op) = passkeys::to_browser(op) {
            self.out.push(ToBrowser::Credentials { page: self.id, doc: self.doc, op });
        }
    }
    fn coord(&mut self, ctx: u32, m: engine::CoordMsg) {
        let (page, doc) = (self.id, self.doc);
        self.out.push(match m {
            engine::CoordMsg::Broadcast(op) => ToBrowser::Broadcast { page, doc, ctx, op },
            engine::CoordMsg::Locks(op) => ToBrowser::Locks { page, doc, ctx, op },
            engine::CoordMsg::Gone => ToBrowser::CoordGone { page, doc, ctx },
        });
    }
    fn post_message(&mut self, target: sillar_protocol::WindowRef, target_origin: &str, data: Vec<u8>, ports: Vec<(u64, u64)>) {
        // Un origen mas largo no es el de ninguna ventana. El tamano de los datos ya lo comprobo
        // quien los serializo.
        if !target_origin.is_empty() && target_origin.len() <= limits::MAX_ORIGIN {
            self.out.push(ToBrowser::PostMessage { page: self.id, doc: self.doc, target, target_origin: target_origin.into(), data: Bytes(data), ports });
        }
    }
    fn window_op(&mut self, op: sillar_protocol::WindowOp) {
        self.out.push(ToBrowser::Window { page: self.id, doc: self.doc, op });
    }
    fn navigate_frame(&mut self, window: Option<sillar_protocol::WindowRef>, name: &str, req: NavigationRequest) {
        (self.navigated, self.leaving) = (true, true);
        let id = self.id();
        let (body, upload) = self.body(id, req.body.map(Arc::from));
        self.out.push(ToBrowser::NavigateFrame {
            page: self.id,
            doc: self.doc,
            window,
            name: name.chars().take(256).collect(),
            url: req.url,
            method: req.method,
            body,
            upload,
            files: req.files,
            content_type: req.content_type,
            user_gesture: req.user_gesture,
            replace: req.replace,
            form: req.form,
            opener: req.opener,
            referrer_policy: req.referrer_policy,
        });
    }
    fn media_open(
        &mut self,
        player: PlayerId,
        url: &str,
        cors: MediaCors,
        mime: &str,
        csp_src: Vec<Vec<String>>,
        blob: Option<(String, sillar_webapi::BlobBytes)>,
        audio: bool,
    ) {
        let mime: String = mime.chars().filter(|c| !c.is_control()).take(64).collect();
        let csp_src = csp_within_limits(csp_src);
        self.out.push(ToBrowser::MediaOpen { page: self.id, doc: self.doc, player, url: url.into(), cors, mime, csp_src, audio });
        if url.starts_with("blob:") {
            self.media_blob(player, blob);
        }
    }
    fn media_command(&mut self, player: PlayerId, command: MediaCommand) {
        if command.is_valid() {
            self.out.push(ToBrowser::MediaCommand { page: self.id, player, command });
        }
    }
    fn media_close(&mut self, player: PlayerId) {
        self.out.push(ToBrowser::MediaClose { page: self.id, player });
    }
    fn media_panel(&mut self, panel: Option<sillar_protocol::MediaPanelInfo>) {
        self.out.push(ToBrowser::MediaPanel { page: self.id, doc: self.doc, panel });
    }
    fn media_open_mse(&mut self, player: PlayerId) {
        self.out.push(ToBrowser::MediaOpenMse { page: self.id, doc: self.doc, player });
    }
    fn audio_open(&mut self, player: PlayerId, sample_rate: u32) {
        let open = ToBrowser::AudioOpen { page: self.id, doc: self.doc, player, sample_rate };
        if open.validate().is_ok() {
            self.out.push(open);
        }
    }
    fn media_mse(&mut self, player: PlayerId, op: sillar_protocol::MseOp) {
        if !op.is_valid() {
            return;
        }
        // De varios "fin del medio" seguidos solo cuenta el ultimo: un script los alterna sin
        // esperar a nada y cada uno seria un mensaje.
        if matches!(op, sillar_protocol::MseOp::End { .. })
            && matches!(self.out.last(), Some(ToBrowser::MediaMse { page, player: p, op: sillar_protocol::MseOp::End { .. } }) if *page == self.id && *p == player)
        {
            self.out.pop();
        }
        self.out.push(ToBrowser::MediaMse { page: self.id, player, op });
    }
    fn fullscreen(&mut self, id: u32, on: bool) {
        self.out.push(ToBrowser::Fullscreen { page: self.id, doc: self.doc, request: id, on });
    }
    fn zoom_wheel(&mut self, zoom_in: bool) {
        self.out.push(ToBrowser::ZoomWheel { page: self.id, zoom_in });
    }
    fn pointer_lock(&mut self, id: u32, on: bool, unadjusted: bool) {
        self.out.push(ToBrowser::PointerLock { page: self.id, doc: self.doc, request: id, on, unadjusted });
    }
    fn picture_in_picture(&mut self, player: PlayerId, ask: sillar_protocol::PipAsk, width: u32, height: u32) {
        self.out.push(ToBrowser::PictureInPicture { page: self.id, doc: self.doc, player, ask, width, height });
    }
    fn frame_fullscreen_exit(&mut self, frame: u32) {
        self.out.push(ToBrowser::FrameFullscreen { page: self.id, doc: self.doc, frame, on: false });
    }
}

/// Listas de la CSP de una peticion dentro de los topes del mensaje: sin las fuentes que no caben
/// (mas estricto); con mas politicas de las que caben, una lista vacia, que lo niega todo.
fn csp_within_limits(lists: Vec<Vec<String>>) -> Vec<Vec<String>> {
    if lists.len() > limits::MAX_CSP_LISTS {
        return vec![Vec::new()];
    }
    let (mut sources, mut bytes) = (limits::MAX_CSP_SOURCES, limits::MAX_CSP_BYTES);
    let mut fits = |s: &String| {
        let fits = !s.is_empty() && sources > 0 && s.len() <= bytes;
        if fits {
            (sources, bytes) = (sources - 1, bytes - s.len());
        }
        fits
    };
    lists.into_iter().map(|l| l.into_iter().filter(|s| fits(s)).collect()).collect()
}
