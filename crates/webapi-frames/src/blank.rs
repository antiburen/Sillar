//! Documento inicial `about:blank` de los marcos, con acceso sincrono.
//!
//! Un `<iframe>` sin `src` ni `srcdoc` (o con `about:blank`) muestra un documento vacio del
//! mismo origen que quien lo contiene, y el estandar lo hace accesible al instante:
//! `contentWindow`, `contentDocument`, sus globales y su DOM, y desde dentro `parent`, `top` y
//! `frameElement`. Aqui ese documento es otra ventana en un realm nuevo del mismo runtime, con
//! su propio `Cx` y su propio arbol. Se crea la primera vez que alguien la pide y se retira
//! cuando el elemento sale del documento o el marco pasa a mostrar otra cosa; aun asi, lo que se
//! tomo de ella sigue funcionando mientras se alcance (ver `Runtime::remove_realm`).
//!
//! Sus tareas (temporizadores, mensajes) corren desde el bucle de la ventana que la contiene.
//! Hereda el origen, la URL base, la CSP y el presupuesto de workers y lienzos de esa ventana.
//!
//! Sus imagenes y hojas se piden con su CSP (ver `loads.rs`).
//!
//! Su estilo, su geometria y lo que se ve de el salen de una vista propia que le hace quien lo
//! contiene (ver [`FrameView`]), del tamano de su elemento, y se pinta dentro de la lista de
//! quien lo contiene; no se crea hasta que alguien pide estilo o geometria o hay algo que
//! pintar.
//!
//! Recibe el raton, la rueda, el foco y el teclado (los atiende quien lo contiene) y lo que
//! piden sus enlaces, formularios y `location` sale por quien lo contiene.
//!
//! No soportado: la vista no aplica el contenido de sus `<link>` ni carga sus imagenes, no
//! descarga fuentes ni medios. Los nodos que pasan de una
//! ventana a otra: ver `transplant.rs`.

use sillar_dom::{Document, NodeData, NodeId};
use sillar_js::{RealmId, Runtime, Value};
use sillar_webapi_core::blank::{
    BLANK_CONTEXT, Child, adopt, children, close, forward, forward_files, forward_socket, forwarded_socket, frame_sandbox, in_realm, is_blank_frame,
    is_retired, kid, kid_nodes, open_channel, renew_sandbox, root, unforward, up,
};
use sillar_webapi_core::cx::{Cx, DocSlot, Res};
use sillar_webapi_core::global::Install;
use sillar_webapi_host::canvas_api::CanvasBackend;
use sillar_webapi_host::csp::Policy;
use sillar_webapi_host::fsaccess::FsCall;
use sillar_webapi_host::gl_backend::{GlPixels, WebGlBackend};
use sillar_webapi_host::host::{
    BlankNavigation, BlankSandbox, BlockingResponse, BoxSizes, Computed, ConsoleLevel, ControlState, CoordOp, Destination, DigestAlgorithm, FetchRequest,
    FrameStep, FrameView, HistoryCommand, Host, ImageState, Intersection, NavigationRequest, OffsetBox, Rect, RequestId, RootMargin, ScreenInfo,
    ScrollBehavior, ScrollMetrics, SheetInfo, SheetRules, StorageError, StorageKind, Viewport, WindowOp, WindowRef, WsData, WsId, WsOpen,
};
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// Documentos en blanco vivos en una pagina (su ventana y las de sus marcos): cada uno cuesta unos
/// 2 MB. Pasado el tope, el marco se queda sin ventana.
const MAX_BLANK: usize = 256;
/// Profundidad maxima del arbol de marcos (la misma que aplica el navegador).
const MAX_DEPTH: u8 = 12;

/// El marco `n` muestra un documento de fuera: escribio desde el, o lo dice el arbol.
fn gone(cx: &Cx, n: NodeId) -> bool {
    let page = cx.page.borrow();
    page.frame.replaced.contains(&n) || page.frame.tree.as_ref().is_some_and(|t| t.elsewhere.contains(&sillar_webapi_core::frames::frame_key(n)))
}

/// El elemento es un marco conectado que muestra su documento inicial, del mismo origen.
pub(crate) fn shows_blank(cx: &Cx, n: NodeId) -> bool {
    let d = cx.doc();
    let Some(e) = d.element(n).filter(|e| sillar_webapi_core::frames::hosts_frame(e)) else { return false };
    if !d.is_connected(n) || gone(cx, n) {
        return false;
    }
    // Aislado sin `allow-same-origin`: su origen es opaco y se ve como de otro origen. Si es
    // el documento el que lo esta (su CSP, o heredado, tambien uno `data:`), su marco tiene
    // otro origen opaco. Uno `data:` sin aislar si comparte el suyo.
    if cx.page.borrow().sandboxed_origin {
        return false;
    }
    if frame_sandbox(cx, n).is_some_and(|s| !s.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case("allow-same-origin"))) {
        return false;
    }
    let src = e.attr("src").map(str::trim);
    let blank =
        e.attr("srcdoc").is_none() && src.is_none_or(|s| s.is_empty() || s.eq_ignore_ascii_case("about:blank") || crate::javascript::url_of(s).is_some());
    blank || pending(cx, &d, n)
}

/// El marco aun carga su primer documento (`srcdoc`, o un `src` que se pide, sea del origen que
/// sea): hasta entonces muestra el inicial, con el origen de quien lo creo, como en los
/// navegadores. Al llegar el suyo, `loaded` y `moved` lo retiran, y la ventana pasa a verse como
/// ese documento deje.
fn pending(cx: &Cx, d: &sillar_dom::Document, n: NodeId) -> bool {
    let Some(e) = d.element(n) else { return false };
    if cx.dead.get() || is_blank_frame(cx) || cx.page.borrow().frame.loaded.contains(&n) {
        return false;
    }
    if crate::frames::member_loaded(cx, n) {
        return false;
    }
    if e.attr("srcdoc").is_some() {
        return true;
    }
    let Some(src) = e.attr("src").map(str::trim).filter(|s| !s.is_empty()) else { return false };
    let page = cx.page.borrow();
    let base = page.frame.base.as_ref().unwrap_or(&page.url);
    base.join(src).is_ok_and(|u| matches!(u.scheme(), "http" | "https" | "data" | "blob"))
}

/// El documento de `n` con el que se esta, `c`, aun espera al que carga: lo que le manden va
/// por el navegador al marco.
fn mark_forward(cx: &Cx, n: NodeId, c: &Child) {
    let waiting = pending(cx, &cx.doc(), n);
    c.cx.page.borrow_mut().frame.forward = waiting.then(|| sillar_webapi_core::frames::frame_key(n));
}

/// Ventana en blanco del marco `n`, creada si hace falta. `None` si el marco no muestra su
/// documento inicial o no se puede crear (limites).
#[doc(hidden)] // para sillar-webapi
pub fn child(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<Option<Child>> {
    if !shows_blank(cx, n) {
        close(cx, rt, n);
        return Ok(None);
    }
    if let Some(c) = kid(cx, n) {
        mark_forward(cx, n, &c);
        return Ok(Some(c));
    }
    if sillar_webapi_core::blank::family(cx).len() > MAX_BLANK || cx.page.borrow().frame.depth >= MAX_DEPTH || cx.realm.get().is_none() {
        return Ok(None);
    }
    let (made, taken) = crate::identity::blank_realm(cx, rt, n);
    let Some(realm) = made else { return Ok(None) };
    let base = sillar_webapi_core::page::base_url(cx);
    let (o, origin) = {
        let p = cx.page.borrow();
        let name =
            sillar_webapi_core::blank::context_name(cx, n).unwrap_or_else(|| cx.doc().element(n).and_then(|e| e.attr("name")).unwrap_or_default().to_string());
        let o = sillar_webapi_core::global::WindowOptions {
            url: "about:blank".into(),
            referrer: p.url.as_str().to_string(),
            languages: p.languages.clone(),
            cookies_allowed: p.cookies_allowed,
            data_blocked: p.data_blocked,
            time_origin: p.time_origin,
            cross_origin_isolated: p.cross_origin_isolated,
            // Ya al instalar: lo que solo existe en un contexto seguro se decide ahi.
            origin: Some(p.origin().serialize()),
            frame_depth: p.frame.depth + 1,
            ancestor_origins: std::iter::once(p.origin().serialize()).chain(p.frame.ancestor_origins.iter().cloned()).collect(),
            frame_name: name,
            budget: cx.wk.budget.borrow().clone(),
            canvas_noise: !cx.cv.no_noise.get(),
            pdf_viewer: p.pdf_viewer,
            ..Default::default()
        };
        (o, p.origin())
    };
    let doc = DocSlot::Owned(Box::new(sillar_html::parse_document("", sillar_html::ParserOptions { scripting: true, ..Default::default() })));
    let me: Rc<RefCell<Weak<Cx>>> = Rc::default();
    let document = NEXT_DOCUMENT.fetch_add(1, Ordering::Relaxed);
    let attribute = frame_sandbox(cx, n);
    let sandbox = sandbox_of(attribute.as_deref());
    let host = Box::new(BlankHost { up: cx.me.borrow().clone(), me: me.clone(), realm, document, viewed: false });
    let terminate = cx.hp().terminate;
    // Su `import()` lo atiende el documento de verdad que la contiene.
    let mut owner = cx.self_rc();
    while let Some((p, _)) = up(&owner) {
        owner = p;
    }
    let made = in_realm(rt, realm, |rt| -> Result<Rc<Cx>, String> {
        let c = sillar_webapi_core::global::install(rt, host, &o, doc, false, Install::Blank(terminate))?;
        sillar_webapi_core::modules::install(&owner, rt);
        Ok(c)
    });
    let c = match made {
        Ok(c) => c,
        Err(e) => {
            rt.remove_realm(realm);
            cx.console(ConsoleLevel::Warn, &format!("The initial document of a frame could not be created: {e}"));
            return Ok(None);
        }
    };
    {
        let mut p = c.page.borrow_mut();
        // El estado de visibilidad es el de la pestana: nace con el de quien lo contiene.
        (p.hidden, p.ev.throttled) = {
            let parent = cx.page.borrow();
            (parent.hidden, parent.ev.throttled)
        };
        p.frame.origin = Some(origin);
        p.frame.base = Some(base);
        p.ready_state = "complete";
        // Lo mismo que la CSP de quien lo crea.
        p.scripts.policies = cx.page.borrow().scripts.policies.clone();
        // Aislado sin `allow-scripts`: en el no corre nada, tampoco lo que le escriban o inserten
        // desde fuera. Queda asi aunque despues cambie el atributo.
        if attribute.is_some_and(|s| !s.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case("allow-scripts"))) {
            p.scripts.policies.extend(sillar_webapi_core::CspPolicy::parse_list("script-src 'none'"));
        }
    }
    // Lo mismo que en una ventana cargada, ya con su origen puesto.
    if let Err(e) = in_realm(rt, realm, |rt| (sillar_webapi_core::areas::areas().hide_unsupported)(&c, rt).map_err(|v| rt.to_js_error(v).to_string())) {
        cx.console(ConsoleLevel::Warn, &format!("The initial document of a frame could not be set up: {e}"));
    }
    // Las ventanas de quien lo contiene se miran al abrir. Como las demas banderas, quedan las de
    // cuando se creo.
    if !sandbox.popups {
        crate::windows::block_popups(&c);
    }
    sillar_webapi_core::blank::set_sandbox(&c, sandbox);
    sillar_webapi_core::extras::born_loaded(&c);
    *me.borrow_mut() = c.me.borrow().clone();
    if !taken {
        crate::identity::keep(cx, rt, n, realm);
    }
    let ch = Child { cx: c, realm };
    adopt(cx, n, ch.clone());
    mark_forward(cx, n, &ch);
    Ok(Some(ch))
}

/// Lo que deja hacer el atributo `sandbox` del elemento. Con el, las ventanas nuevas solo se abren
/// si puede abrirlas y ademas salen sin el aislamiento: una pestana no lo hereda, como en un marco
/// cargado.
fn sandbox_of(attr: Option<&str>) -> BlankSandbox {
    let Some(s) = attr else { return BlankSandbox::default() };
    let has = |flag: &str| s.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case(flag));
    BlankSandbox {
        sandboxed: true,
        forms: has("allow-forms"),
        popups: has("allow-popups") && has("allow-popups-to-escape-sandbox"),
        top: has("allow-top-navigation"),
        top_by_user: has("allow-top-navigation-by-user-activation"),
        modals: has("allow-modals"),
    }
}

/// El documento no dibuja nada: ni contenido en `body`, ni atributos que le den fondo, ni hojas.
fn renders_nothing(d: &Document) -> bool {
    let Some(root) = d.document_element() else { return true };
    let bare = |n| d.element(n).is_some_and(|e| e.attributes.is_empty());
    bare(root)
        && d.descendants(root).all(|n| match d.element(n) {
            Some(e) => (e.is_html("head") || e.is_html("body")) && e.attributes.is_empty(),
            None => !matches!(d.get(n).map(|x| &x.data), Some(NodeData::Text(t)) if !t.trim().is_empty()),
        })
}

/// Antes de pintar la pagina: cada documento en blanco pone al dia lo que se ve de el, los de
/// dentro primero.
#[doc(hidden)] // para sillar-webapi
pub fn prepare_paint(cx: &Cx) {
    for k in children(cx) {
        prepare_paint(&k.cx);
        let selection = sillar_webapi_core::range::selection_points(&k.cx);
        let doc = k.cx.doc();
        if let Ok(mut h) = k.cx.host.try_borrow_mut() {
            h.prepare_frame_paint(&doc, selection);
        }
    }
}

/// El marco `n` termino de cargar (`again`: no es la primera vez): si ya no muestra su documento
/// inicial, o el que carga se rige por otro `sandbox`, la ventana en blanco se retira.
#[doc(hidden)] // para sillar-webapi
pub fn loaded(cx: &Cx, rt: &mut Runtime, n: NodeId, again: bool) {
    // Uno en blanco que pidio otra direccion y carga otra vez es que se fue: si lo que hay no es
    // un documento del agente, es de fuera.
    if again && cx.page.borrow().frame.away.contains(&n) && !crate::frames::member_loaded(cx, n) {
        cx.page.borrow_mut().frame.replaced.insert(n);
    }
    if renew_sandbox(cx, n, again) || kid(cx, n).is_some() && !shows_blank(cx, n) {
        close(cx, rt, n);
    }
    crate::identity::refresh(cx, rt, n);
}

/// Desde el marco `n` escribio un documento de fuera (lo dice el navegador, con su origen): ya es
/// el que hay, aunque aun cargue, y quien conteste a `source` tiene que llegar a el.
pub(crate) fn replaced(cx: &Cx, rt: &mut Runtime, n: NodeId) {
    {
        let mut page = cx.page.borrow_mut();
        page.frame.loaded.insert(n);
        page.frame.replaced.insert(n);
    }
    loaded(cx, rt, n, false);
}

/// Los marcos de esas claves dejaron de mostrar algo del agente, o dejaron de mostrar algo de fuera
/// (lo dice el arbol del navegador, hayan escrito o terminado de cargar o no): sus ventanas pasan a
/// ser lo que ahora se ve.
#[doc(hidden)] // para sillar-webapi
pub fn moved(cx: &Cx, rt: &mut Runtime, keys: &[u32]) {
    for &k in keys {
        let Some(n) = cx.doc().node_at(k as usize) else { continue };
        if kid(cx, n).is_some() && !shows_blank(cx, n) {
            close(cx, rt, n);
        }
        crate::identity::refresh(cx, rt, n);
    }
}

/// Retira las ventanas de marcos que ya no muestran su documento inicial.
#[doc(hidden)] // para sillar-webapi
pub fn prune(cx: &Cx, rt: &mut Runtime) {
    crate::javascript::forget_disconnected(cx);
    for n in kid_nodes(cx) {
        if !shows_blank(cx, n) {
            close(cx, rt, n);
        }
    }
    for k in children(cx) {
        prune(&k.cx, rt);
    }
}

/// `window.parent` de un documento en blanco.
pub(crate) fn parent(cx: &Cx, rt: &mut Runtime) -> Option<Value> {
    let (p, _) = up(cx)?;
    rt.realm_global(p.realm.get()?)
}

/// `window.top` de un documento en blanco: el de quien lo contiene.
pub(crate) fn top(cx: &Cx, rt: &mut Runtime) -> Option<Res<Value>> {
    let (p, _) = up(cx)?;
    let realm = p.realm.get()?;
    Some(in_realm(rt, realm, |rt| crate::frames::top(&p, rt)))
}

/// `iframe.contentDocument`.
#[doc(hidden)] // para sillar-webapi
pub fn content_document(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<Value> {
    // El documento del agente que ya cargo en el marco.
    let key = sillar_webapi_core::frames::frame_key(n);
    if cx.doc().is_connected(n)
        && let Some(page) = crate::frames::member_page(cx, &sillar_webapi_host::host::WindowRef::Child(key))
        && let Some(m) = sillar_webapi_core::agent::member(cx, page)
    {
        let root = m.cx.doc().root();
        return in_realm(rt, m.realm, |rt| m.cx.wrap(rt, root));
    }
    let Some(c) = child(cx, rt, n)? else { return Ok(Value::NULL) };
    let root = c.cx.doc().root();
    in_realm(rt, c.realm, |rt| c.cx.wrap(rt, root))
}

/// Para distinguir los documentos que un mismo elemento de marco va mostrando.
static NEXT_DOCUMENT: AtomicU32 = AtomicU32::new(1);

/// Un documento `about:blank` no es referente de lo que pide ni de los workers que crea (como en
/// Chrome), salvo que la peticion diga otro.
fn no_referrer(request: &mut FetchRequest) {
    if matches!(request.destination, Destination::Empty | Destination::Worker) && request.referrer.source.as_deref().is_none_or(|s| s.starts_with("about:")) {
        request.referrer.source = Some(String::new());
    }
}

/// Integrador de un documento en blanco: lo poco que necesita se lo pide a quien lo contiene,
/// que es del mismo origen. Su estilo y su geometria salen de una vista que le hace quien lo
/// contiene, por [`FrameView`]; se crea la primera vez que se le preguntan.
struct BlankHost {
    up: Weak<Cx>,
    /// La ventana en blanco a la que sirve, y su realm.
    me: Rc<RefCell<Weak<Cx>>>,
    realm: RealmId,
    /// Ver [`FrameStep::document`].
    document: u32,
    /// Ya tiene vista: hay que contarle los cambios del arbol.
    viewed: bool,
}

impl BlankHost {
    /// El marco que muestra este documento, si sigue a la vista.
    fn step(&self) -> Option<(Rc<Cx>, FrameStep)> {
        let me = self.me.borrow().upgrade().filter(|cx| !is_retired(cx))?;
        let (parent, element) = up(&me)?;
        Some((parent, FrameStep { element, document: self.document }))
    }

    /// Hace la vista de este documento, `doc`, o la pone al tamano que tiene ahora su marco.
    /// Con `paint`, solo si se ve.
    fn open(&mut self, doc: &Document, paint: bool) -> bool {
        let Some((parent, step)) = self.step() else { return false };
        let Some(me) = self.me.borrow().upgrade() else { return false };
        let page = me.page.borrow();
        let outer = parent.doc();
        let open = self.with(false, |h| h.open_frame_view(&[], &outer, step, doc, &page.scripts.policies, paint));
        // Una vista recien hecha no sabe lo que los scripts ya habian puesto en los controles: se
        // apuntan todos para la siguiente puesta al dia.
        if open
            && !self.viewed
            && let Ok(mut unsynced) = me.unsynced.try_borrow_mut()
        {
            let control = |n: &NodeId| doc.element(*n).is_some_and(|e| ["input", "select", "textarea"].iter().any(|t| e.is_html(t)));
            unsynced.extend(doc.descendants(doc.root()).filter(control));
        }
        self.viewed |= open;
        open
    }

    /// Pregunta a la vista de este documento; `default` si no la puede tener.
    fn measure<R>(&mut self, doc: &Document, default: R, f: impl FnOnce(&mut dyn FrameView) -> R) -> R {
        if !self.open(doc, false) {
            return default;
        }
        let (mut f, mut out) = (Some(f), default);
        self.frame_view(&[], &mut |v| {
            if let Some(f) = f.take() {
                out = f(v);
            }
        });
        out
    }

    /// Como [`BlankHost::measure`] para lo que no trae el documento.
    fn ask<R>(&mut self, default: R, f: impl FnOnce(&mut dyn FrameView) -> R) -> R {
        let Some(me) = self.me.borrow().upgrade() else { return default };
        let doc = me.doc();
        self.measure(&doc, default, f)
    }

    /// Cuenta un cambio a la vista, si ya la hay.
    fn tell(&mut self, mut f: impl FnMut(&mut dyn FrameView)) {
        if self.viewed {
            self.frame_view(&[], &mut f);
        }
    }

    /// Como [`BlankHost::tell`] para un cambio que puede verse.
    fn changed(&mut self, f: impl FnMut(&mut dyn FrameView)) {
        self.tell(f);
        // Lo cambiado aqui no mueve nada de quien contiene: sus observadores hay que mirarlos.
        if let Some(me) = self.me.borrow().upgrade()
            && let Ok(mut page) = me.page.try_borrow_mut()
            && page.ev.observers
        {
            page.ev.observing = true;
        }
        self.with((), |h| h.frame_content_changed());
    }

    /// Este documento y la ventana de verdad por la que sale lo que pide. `None` si ya salio de
    /// su marco: entonces no pide nada.
    fn live(&self) -> Option<(Rc<Cx>, Rc<Cx>)> {
        let me = self.me.borrow().upgrade().filter(|cx| !is_retired(cx))?;
        let top = root(&me);
        Some((me, top))
    }

    /// La ventana de verdad y el numero de contexto con el que este documento (`worker` 0) o uno
    /// de sus workers habla por ella de IndexedDB, Cache Storage, `BroadcastChannel` y Web Locks;
    /// le llega lo que contesten
    /// mientras siga en su marco. Tambien sin estar ya en el, para despedirse.
    fn channel(&self, worker: u32) -> Option<(Rc<Cx>, u32)> {
        let cx = self.me.borrow().upgrade()?;
        let (top, ctx) = (root(&cx), if worker == 0 { BLANK_CONTEXT | self.document } else { worker });
        if !is_retired(&cx) {
            open_channel(&top, ctx, Child { cx, realm: self.realm });
        }
        Some((top, ctx))
    }

    fn want(&mut self, node: NodeId, forced: bool) {
        let Some(cx) = self.me.borrow().upgrade().filter(|cx| !is_retired(cx)) else { return };
        sillar_webapi_core::blank::want_resource(&cx, node, forced);
        self.with((), |h| h.blank_changed());
    }

    fn with<R>(&self, d: R, f: impl FnOnce(&mut dyn Host) -> R) -> R {
        let Some(p) = self.up.upgrade() else { return d };
        let Ok(mut h) = p.host.try_borrow_mut() else { return d };
        f(&mut **h)
    }
}

impl Host for BlankHost {
    fn print_ask(&mut self) -> Option<bool> {
        self.with(None, |h| h.print_ask())
    }
    fn print_pages(&mut self, doc: Option<&Document>, title: &str) {
        // Sin vista (retirado, o su elemento sin caja) se dice arriba que no hay PDF.
        let printed = doc.is_some_and(|doc| {
            self.measure(doc, false, |v| {
                v.print_pages(doc, title);
                true
            })
        });
        if !printed {
            self.with((), |h| h.print_pages(None, title));
        }
    }
    fn open_frame_view(&mut self, chain: &[FrameStep], outer: &Document, step: FrameStep, inner: &Document, policies: &[Policy], paint: bool) -> bool {
        // La propia primero: sin ella no hay donde medir el marco de dentro.
        let Some((_, mine)) = self.step() else { return false };
        let Some(me) = self.me.borrow().upgrade() else { return false };
        if !self.open(&me.doc(), paint) {
            return false;
        }
        let path: Vec<FrameStep> = std::iter::once(mine).chain(chain.iter().copied()).collect();
        self.with(false, |h| h.open_frame_view(&path, outer, step, inner, policies, paint))
    }
    fn frame_view(&mut self, chain: &[FrameStep], f: &mut dyn FnMut(&mut dyn FrameView)) {
        let Some((_, mine)) = self.step() else { return };
        let path: Vec<FrameStep> = std::iter::once(mine).chain(chain.iter().copied()).collect();
        self.with((), |h| h.frame_view(&path, f));
    }
    fn close_frame_view(&mut self, chain: &[FrameStep], step: FrameStep) {
        // Tambien si este ya se retiro: hay que soltar lo de dentro.
        let Some((_, element)) = self.me.borrow().upgrade().and_then(|cx| up(&cx)) else { return };
        let path: Vec<FrameStep> = std::iter::once(FrameStep { element, document: self.document }).chain(chain.iter().copied()).collect();
        self.with((), |h| h.close_frame_view(&path, step));
    }
    fn retire_frame(&mut self) {
        let Some((_, element)) = self.me.borrow().upgrade().and_then(|cx| up(&cx)) else { return };
        if std::mem::take(&mut self.viewed) {
            let step = FrameStep { element, document: self.document };
            self.with((), |h| h.close_frame_view(&[], step));
        }
    }
    fn prepare_frame_paint(&mut self, doc: &Document, selection: Option<((NodeId, u32), (NodeId, u32))>) {
        // Uno vacio que nadie midio no tiene nada que pintar, ni le hace falta vista.
        if (!self.viewed && renders_nothing(doc)) || !self.open(doc, true) {
            return;
        }
        self.frame_view(&[], &mut |v| v.prepare_paint(doc, selection));
    }
    fn frame_content_changed(&mut self) {
        self.with((), |h| h.frame_content_changed());
    }
    /// Sus fotogramas son los de quien lo contiene. Una ventana retirada no pide ninguno.
    fn request_animation_frame(&mut self) {
        if self.step().is_some() {
            self.with((), |h| h.request_animation_frame());
        }
    }
    fn input_frame(&mut self, open: Option<&Document>) -> Option<u32> {
        if let Some(doc) = open
            && !self.open(doc, true)
        {
            return None;
        }
        Some(self.document)
    }
    /// Como la de quien contiene el marco, si su foco esta en el.
    fn has_focus(&mut self) -> bool {
        let held = self.step().is_some_and(|(parent, step)| parent.page.borrow().focused == Some(step.element));
        held && self.with(false, |h| h.has_focus())
    }
    /// Si el teclado de la pestana esta en otro documento, quien contiene el marco lo pide.
    fn focus_wanted(&mut self, _: Option<NodeId>) {
        self.with((), |h| h.focus_wanted(None));
    }
    fn focus_changed(&mut self, doc: &Document, node: Option<NodeId>) {
        self.changed(|v| v.focus_changed(doc, node));
    }
    /// Las ventanas que abre salen por quien lo contiene: el navegador ve la pagina, con su origen,
    /// su CSP y su gesto. `close()` de su propia ventana y `opener` no salen.
    fn window_op(&mut self, op: WindowOp) {
        if matches!(op, WindowOp::Open { .. } | WindowOp::Close(Some(WindowRef::Popup(_))) | WindowOp::Focus(WindowRef::Popup(_))) {
            self.with((), |h| h.window_op(op));
        }
    }
    /// Los lienzos son de quien contiene el marco, que es quien sabe hacerlos.
    fn canvas_backend(&mut self) -> Option<Box<dyn CanvasBackend>> {
        self.with(None, |h| h.canvas_backend())
    }
    fn gl_scope(&mut self) -> (u32, u64) {
        self.with((0, 0), |h| h.gl_scope())
    }
    fn gl_still(&mut self, ctx: u32) -> Option<GlPixels> {
        self.with(None, |h| h.gl_still(ctx))
    }
    fn webgl_backend(&mut self) -> Option<Box<dyn WebGlBackend>> {
        self.with(None, |h| h.webgl_backend())
    }
    fn webgl2_enabled(&mut self) -> bool {
        self.with(false, |h| h.webgl2_enabled())
    }
    /// La interfaz esta, como en la ventana; lo que se pida con ella se contesta aqui (ver
    /// `sillar-webapi-sw`).
    fn service_workers(&mut self) -> bool {
        self.with(false, |h| h.service_workers())
    }
    fn viewport(&mut self) -> Viewport {
        let hidden = Viewport { width: 0.0, height: 0.0, ..Viewport::default() };
        self.ask(hidden, |v| v.viewport())
    }
    fn screen_info(&mut self) -> Option<ScreenInfo> {
        self.with(None, |h| h.screen_info())
    }
    fn client_rects(&mut self, doc: &Document, node: NodeId) -> Vec<Rect> {
        self.measure(doc, Vec::new(), |v| v.client_rects(doc, node))
    }
    fn range_rects(&mut self, doc: &Document, start: (NodeId, u32), end: (NodeId, u32)) -> Vec<Rect> {
        self.measure(doc, Vec::new(), |v| v.range_rects(doc, start, end))
    }
    fn scroll_metrics(&mut self, doc: &Document, node: Option<NodeId>) -> ScrollMetrics {
        self.measure(doc, ScrollMetrics::default(), |v| v.scroll_metrics(doc, node))
    }
    fn offset_box(&mut self, doc: &Document, node: NodeId) -> OffsetBox {
        self.measure(doc, OffsetBox::default(), |v| v.offset_box(doc, node))
    }
    fn box_sizes(&mut self, doc: &Document, node: NodeId) -> Option<BoxSizes> {
        self.measure(doc, None, |v| v.box_sizes(doc, node))
    }
    fn intersection(&mut self, doc: &Document, target: NodeId, root: Option<NodeId>, margin: RootMargin, scroll: RootMargin) -> Option<Intersection> {
        self.measure(doc, None, |v| v.intersection(doc, target, root, margin, scroll))
    }
    fn element_from_point(&mut self, doc: &Document, x: f64, y: f64) -> Option<NodeId> {
        self.measure(doc, None, |v| v.element_from_point(doc, x, y))
    }
    fn elements_from_point(&mut self, doc: &Document, x: f64, y: f64) -> Vec<NodeId> {
        self.measure(doc, Vec::new(), |v| v.elements_from_point(doc, x, y))
    }
    fn computed_style(&mut self, doc: &Document, node: NodeId, pseudo: Option<&str>) -> Option<Computed> {
        self.measure(doc, None, |v| v.computed_style(doc, node, pseudo))
    }
    fn resolved_style(&mut self, doc: &Document, node: NodeId, pseudo: Option<&str>) -> Option<Computed> {
        self.measure(doc, None, |v| v.resolved_style(doc, node, pseudo))
    }
    fn used_value(&mut self, doc: &Document, node: NodeId, pseudo: Option<&str>, property: &str) -> Option<String> {
        self.measure(doc, None, |v| v.used_value(doc, node, pseudo, property))
    }
    fn media_matches(&mut self, query: &str) -> bool {
        self.ask(false, |v| v.media_matches(query))
    }
    fn style_sheets(&mut self, doc: &Document) -> Vec<SheetInfo> {
        self.measure(doc, Vec::new(), |v| v.style_sheets(doc))
    }
    fn style_sheet(&mut self, id: u64) -> Option<Rc<SheetRules>> {
        self.ask(None, |v| v.style_sheet(id))
    }
    fn modify_style_sheet(&mut self, id: u64, f: &mut dyn FnMut(&mut SheetRules)) -> bool {
        self.ask(false, |v| v.modify_style_sheet(id, f))
    }
    fn node_inserted(&mut self, doc: &Document, node: NodeId) {
        self.changed(|v| v.node_inserted(doc, node));
    }
    fn node_removed(&mut self, doc: &Document, parent: NodeId, node: NodeId, prev: Option<NodeId>, next: Option<NodeId>) {
        self.changed(|v| v.node_removed(doc, parent, node, prev, next));
    }
    fn attribute_changed(&mut self, doc: &Document, node: NodeId, name: &str, old: Option<&str>) {
        self.changed(|v| v.attribute_changed(doc, node, name, old));
    }
    fn text_changed(&mut self, doc: &Document, parent: NodeId) {
        self.changed(|v| v.text_changed(doc, parent));
    }
    fn control_synced(&mut self, doc: &Document, node: NodeId, state: &ControlState) {
        self.changed(|v| v.control_synced(doc, node, state));
    }
    fn cssom_style(&mut self, node: NodeId, text: &str) {
        self.changed(|v| v.cssom_style(node, text));
    }
    fn style_attr_applied(&mut self, doc: &Document, node: NodeId) -> bool {
        let mut applied = true;
        self.tell(|v| applied = v.style_attr_applied(doc, node));
        applied
    }
    fn csp_added(&mut self, doc: &Document, header: &str) {
        self.changed(|v| v.csp_added(doc, header));
    }
    fn now(&mut self) -> f64 {
        self.with(0.0, |h| h.now())
    }
    /// Lo que se pide desde aqui sale por quien lo contiene, con el sitio de quien pide: enlaces,
    /// formularios y `location`. Navegar el documento inicial de un marco que aun carga es navegar
    /// el marco.
    fn navigate(&mut self, mut request: NavigationRequest) {
        let Some(me) = self.me.borrow().upgrade() else { return };
        let target = request.target.trim();
        let name = me.page.borrow().window_name.clone();
        if target.is_empty() || target.eq_ignore_ascii_case("_self") || (!name.is_empty() && target == name) {
            request.target = "_self".into();
        }
        let key = me.page.borrow().frame.forward;
        if let Some(key) = key.filter(|_| request.method == "GET" && request.target == "_self") {
            self.with((), |h| h.navigate_window(WindowRef::Child(key), &request.url, request.replace, request.user_gesture));
            return;
        }
        // Un documento que ya salio (su oyente quito el marco) no navega nada.
        let Some((_, step)) = self.step() else { return };
        let (rel, referrer_policy) = {
            let doc = me.doc();
            let source = request.source.take().and_then(|n| doc.element(n));
            let link = source.filter(|e| e.is_html("a") || e.is_html("area"));
            (source.and_then(|e| e.attr("rel")).unwrap_or_default().to_string(), link.and_then(|e| e.attr("referrerpolicy")).map(str::to_string))
        };
        let sandbox = sillar_webapi_core::blank::sandbox(&me);
        let outside = ["http:", "https:", "data:"].iter().any(|s| request.url.starts_with(s));
        if outside
            && request.target == "_self"
            && (!request.form || sandbox.forms)
            && let Some((parent, _)) = self.step()
        {
            parent.page.borrow_mut().frame.away.insert(step.element);
        }
        let navigation = BlankNavigation { request, frame: step.element, depth: 0, rel, referrer_policy, sandbox, background: false };
        self.with((), |h| h.navigate_blank(navigation));
    }
    /// La de un documento en blanco de dentro, que sigue subiendo.
    fn navigate_blank(&mut self, mut navigation: BlankNavigation) {
        let Some((_, step)) = self.step() else { return };
        navigation.frame = step.element;
        navigation.depth = navigation.depth.saturating_add(1);
        self.with((), |h| h.navigate_blank(navigation));
    }
    fn scroll_to(&mut self, doc: &Document, node: Option<NodeId>, x: f64, y: f64, behavior: ScrollBehavior) {
        if self.open(doc, false) {
            self.changed(|v| v.scroll(doc, node, (x, y), behavior, false));
        }
    }
    fn scroll_relative(&mut self, doc: &Document, node: Option<NodeId>, x: f64, y: f64, behavior: ScrollBehavior) {
        if self.open(doc, false) {
            self.changed(|v| v.scroll(doc, node, (x, y), behavior, true));
        }
    }
    fn scroll_into_view(&mut self, doc: &Document, node: NodeId, block: &str, _inline: &str, _behavior: ScrollBehavior) {
        if self.open(doc, false)
            && let Some((_, step)) = self.step()
        {
            self.with((), |h| h.reveal_blank(&[step], node, block));
        }
    }
    fn reveal_blank(&mut self, chain: &[FrameStep], node: NodeId, block: &str) {
        let Some((_, mine)) = self.step() else { return };
        let path: Vec<FrameStep> = std::iter::once(mine).chain(chain.iter().copied()).collect();
        self.with((), |h| h.reveal_blank(&path, node, block));
    }
    fn random_bytes(&mut self, out: &mut [u8]) {
        let Some(p) = self.up.upgrade() else { return };
        if let Ok(mut h) = p.host.try_borrow_mut() {
            h.random_bytes(out);
        }
    }
    fn console(&mut self, level: ConsoleLevel, message: &str, source: &str, line: u32) {
        self.with((), |h| h.console(level, message, source, line));
    }
    fn storage_get(&mut self, kind: StorageKind, key: &str) -> Result<Option<String>, StorageError> {
        self.with(Err(StorageError::Denied), |h| h.storage_get(kind, key))
    }
    fn storage_set(&mut self, kind: StorageKind, key: &str, value: &str) -> Result<(), StorageError> {
        self.with(Err(StorageError::Denied), |h| h.storage_set(kind, key, value))
    }
    fn storage_remove(&mut self, kind: StorageKind, key: &str) -> Result<(), StorageError> {
        self.with(Err(StorageError::Denied), |h| h.storage_remove(kind, key))
    }
    fn storage_clear(&mut self, kind: StorageKind) -> Result<(), StorageError> {
        self.with(Err(StorageError::Denied), |h| h.storage_clear(kind))
    }
    fn storage_keys(&mut self, kind: StorageKind) -> Result<Vec<String>, StorageError> {
        self.with(Err(StorageError::Denied), |h| h.storage_keys(kind))
    }
    /// Imagenes y hojas: se apuntan en su documento y las pide quien tiene red.
    fn resource_element_changed(&mut self, doc: &Document, node: NodeId) {
        if doc.element(node).is_some_and(|e| e.is_style()) {
            self.changed(|v| v.node_inserted(doc, node));
        }
        if doc.element(node).is_some_and(|e| e.is_html("img") || e.is_html("link")) {
            self.want(node, false);
        }
    }
    fn image_changed(&mut self, _doc: &Document, node: NodeId, forced: bool) {
        self.want(node, forced);
    }
    fn image_state(&mut self, _doc: &Document, node: NodeId) -> ImageState {
        self.me.borrow().upgrade().and_then(|cx| sillar_webapi_core::blank::resource(&cx, node)).unwrap_or_default()
    }
    fn blank_changed(&mut self) {
        self.with((), |h| h.blank_changed());
    }
    /// `stop()` en el documento inicial de un marco que aun carga: deja de cargarse.
    fn history_command(&mut self, command: HistoryCommand) {
        let key = self.me.borrow().upgrade().and_then(|cx| cx.page.borrow().frame.forward);
        if let Some(frame) = key.filter(|_| command == HistoryCommand::Stop) {
            self.with((), |h| h.history_command(HistoryCommand::StopFrame { frame }));
        }
    }
    /// `fetch`, `XMLHttpRequest`, balizas y los scripts que escribe o inserta: los pide la ventana
    /// de verdad (con su origen, sus cookies y su politica) y la respuesta es de este documento.
    fn fetch(&mut self, mut request: FetchRequest) -> Option<RequestId> {
        if !matches!(request.destination, Destination::Script | Destination::Empty) {
            return None;
        }
        let (cx, top) = self.live()?;
        no_referrer(&mut request);
        let id = top.host.try_borrow_mut().ok()?.fetch(request)?;
        forward(&top, id, Child { cx, realm: self.realm });
        Some(id)
    }
    /// Las de sus workers: el navegador las juzga con la CSP de cada uno.
    fn fetch_from_worker(&mut self, mut request: FetchRequest, worker: u32) -> Option<RequestId> {
        if worker == 0 {
            return self.fetch(request);
        }
        no_referrer(&mut request);
        let (cx, top) = self.live()?;
        let id = top.host.try_borrow_mut().ok()?.fetch_from_worker(request, worker)?;
        forward(&top, id, Child { cx, realm: self.realm });
        Some(id)
    }
    fn fetch_blocking(&mut self, mut request: FetchRequest, limit: Duration, max_bytes: usize) -> Option<BlockingResponse> {
        let (_, top) = self.live()?;
        no_referrer(&mut request);
        top.host.try_borrow_mut().ok()?.fetch_blocking(request, limit, max_bytes)
    }
    fn navigable_gone(&mut self) -> bool {
        self.with(false, |h| h.navigable_gone())
    }
    fn sync_xhr_allowed(&mut self) -> bool {
        self.with(false, |h| h.sync_xhr_allowed())
    }
    fn net_read(&mut self, id: RequestId, bytes: usize) {
        self.with((), |h| h.net_read(id, bytes));
    }
    fn abort_fetch(&mut self, id: RequestId) {
        if let Some(cx) = self.me.borrow().upgrade() {
            unforward(&root(&cx), id);
        }
        self.with((), |h| h.abort_fetch(id));
    }
    fn ws_open(&mut self, request: WsOpen) -> Option<WsId> {
        let (cx, top) = self.live()?;
        let id = top.host.try_borrow_mut().ok()?.ws_open(request)?;
        forward_socket(&top, id, Child { cx, realm: self.realm });
        Some(id)
    }
    fn ws_send(&mut self, id: WsId, data: WsData) {
        self.with((), |h| h.ws_send(id, data));
    }
    fn ws_close(&mut self, id: WsId, code: Option<u16>, reason: &str) {
        self.with((), |h| h.ws_close(id, code, reason));
    }
    fn ws_abort(&mut self, id: WsId) {
        if let Some(cx) = self.me.borrow().upgrade() {
            forwarded_socket(&root(&cx), id, true);
        }
        self.with((), |h| h.ws_abort(id));
    }
    fn digest(&mut self, algorithm: DigestAlgorithm, data: &[u8]) -> Option<Vec<u8>> {
        self.with(None, |h| h.digest(algorithm, data))
    }
    fn idb_send(&mut self, ctx: u32, data: Vec<u8>) {
        if let Some((top, own)) = self.channel(ctx)
            && let Ok(mut h) = top.host.try_borrow_mut()
        {
            h.idb_send(own, data);
        }
    }
    fn cache_send(&mut self, ctx: u32, data: Vec<u8>) {
        if let Some((top, own)) = self.channel(ctx)
            && let Ok(mut h) = top.host.try_borrow_mut()
        {
            h.cache_send(own, data);
        }
    }
    fn coord_send(&mut self, ctx: u32, op: CoordOp) {
        // Quitado el marco, el navegador ya solto lo suyo: no se le vuelve a dar de alta.
        if self.me.borrow().upgrade().is_none_or(|cx| is_retired(&cx)) {
            return;
        }
        if let Some((top, own)) = self.channel(ctx)
            && let Ok(mut h) = top.host.try_borrow_mut()
        {
            h.coord_send(own, op);
        }
    }
    fn document_pip(&mut self) -> bool {
        self.with(false, |h| h.document_pip())
    }
    fn passkeys(&mut self) -> bool {
        self.with(false, |h| h.passkeys())
    }
    fn devices(&mut self) -> bool {
        self.with(false, |h| h.devices())
    }
    /// Como la ventana; decodificar aqui falla con `NotSupportedError`.
    fn video_codecs(&mut self) -> bool {
        self.with(false, |h| h.video_codecs())
    }
    fn device_allowed(&mut self, what: sillar_webapi_host::devices::Policy) -> bool {
        self.with(false, |h| h.device_allowed(what))
    }
    // Los selectores y los archivos del origen, como en la pagina.
    fn file_system(&mut self) -> bool {
        self.with(false, |h| h.file_system())
    }
    fn private_files(&mut self) -> bool {
        self.with(false, |h| h.private_files())
    }
    /// Como `fetch`: lo pide la ventana de verdad y la respuesta es de este documento. Solo con su
    /// mismo origen, que es al que el navegador concede.
    fn fs_call(&mut self, call: FsCall) -> Option<u32> {
        let (cx, top) = self.live()?;
        let origin = cx.page.borrow().origin();
        if origin.is_opaque() || origin != top.page.borrow().origin() {
            return None;
        }
        let id = top.host.try_borrow_mut().ok()?.fs_call(call)?;
        forward_files(&top, id, Child { cx, realm: self.realm });
        Some(id)
    }
    fn cookie_get(&mut self) -> String {
        self.with(String::new(), |h| h.cookie_get())
    }
    fn cookie_set(&mut self, cookie: &str) {
        self.with((), |h| h.cookie_set(cookie));
    }
}
