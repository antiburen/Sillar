//! Ventanas que se abren unas a otras (`window.open` y enlaces con destino). Quien alcanza a quien
//! lo decide solo el navegador: una ventana es una pestana de la aplicacion, que dice que pagina
//! muestra ([`Processes::tab_page`]) y cuando se cierra ([`Processes::tab_closed`]); la que se abre
//! desde otra forma con ella un grupo, y solo dentro de su grupo se ven. Un documento con otra
//! `Cross-Origin-Opener-Policy` deja el grupo: ni abre ni lo alcanzan.

use crate::delivery::Payer;
use crate::host::{PageEvent, PageNavigation, Processes, SiteKey, broker, push_console};
use sillar_net::headers::Headers;
use sillar_net::isolation::{Coop, coep, coop, isolated};
use sillar_protocol::{Disposition, DocumentId, FrameId, PageId, PopupFeatures, ReferrerPolicy, ToRenderer, WindowOp, WindowRef, WindowState, sandbox};
use sillar_url::{Origin, Url};
use sillar_webapi::MAX_POPUPS;
use std::collections::HashMap;

/// Ventanas que se siguen en total.
const MAX_WINDOWS: usize = 1024;
/// Referencias repartidas que se recuerdan antes de olvidar las de documentos que ya no estan.
const MAX_REFS: usize = 4096;

/// Lo que abrio un `window.open`: una ventana o un marco que ya tenia ese nombre.
#[derive(Clone, Copy, PartialEq)]
enum Target {
    Window(u32),
    Frame(FrameId),
}

/// Lo que un documento abrio con una clave.
struct Opened {
    target: Target,
    /// La direccion que se le dio, mientras la ventana muestra un documento de su origen.
    told: Option<String>,
}

/// La `Cross-Origin-Opener-Policy` de un documento y si con su COEP aisla: el
/// `same-origin-plus-COEP` del estandar, que no casa con `same-origin`.
type OpenerPolicy = (Coop, bool);

struct Win {
    /// Pestana de la aplicacion; `None` hasta que la crea.
    tab: Option<u64>,
    /// Pagina con el documento que se ve; `None` mientras es el `about:blank` inicial.
    page: Option<PageId>,
    group: u32,
    /// Quien la abrio: su ventana y, si fue uno de sus marcos, cual.
    opener: Option<(u32, Option<FrameId>)>,
    name: String,
    /// La abrio un script o un enlace: ese documento puede cerrarse.
    script_opened: bool,
    coop: OpenerPolicy,
    /// Banderas `sandbox` que impone a sus documentos (heredadas de quien la abrio).
    sandbox: u32,
    /// Origen de su documento (el inicial hereda el de quien la abre).
    origin: Option<Origin>,
    /// Aun no ha cargado ningun documento.
    blank: bool,
    /// La abrio un marco con `sandbox`, o una asi: sus documentos no comparten agente con los de
    /// otras ventanas.
    apart: bool,
    asleep: Option<Asleep>,
    /// Es una ventana flotante de documento: la pidio `opener`.
    picture: bool,
}

/// Una emergente en blanco cuyo documento inicial puede crear quien la abrio (la pagina `page`,
/// con su documento `doc`, que la llama `key`) y que entonces necesita una pagina.
struct Asleep {
    page: PageId,
    doc: DocumentId,
    key: u32,
    url: Url,
    /// Lo que hereda, como estaba al abrirla.
    inherited: std::sync::Arc<crate::Inherited>,
    /// Quien la abrio ya lo creo: la pagina que cargue su `about:blank` se lo queda.
    woken: bool,
}

#[derive(Default)]
pub(crate) struct Windows {
    next: u32,
    all: HashMap<u32, Win>,
    tabs: HashMap<u64, u32>,
    pages: HashMap<PageId, u64>,
    /// COOP del documento de cada pagina de nivel superior.
    coop: HashMap<PageId, OpenerPolicy>,
    /// `window.open` de cada documento, por la clave que el eligio.
    keys: HashMap<(PageId, DocumentId, u32), Opened>,
    /// Documentos que tienen una referencia a una ventana: se enteran de que se cierra.
    watchers: Vec<(PageId, DocumentId, WindowRef, u32)>,
    /// Documentos cuya ventana solto su `opener` mientras estaban en ella: la referencia que
    /// guarden sigue valiendo (HTML, el setter de `opener`). La ventana y, si fue uno, el marco.
    dropped: HashMap<(PageId, DocumentId), (u32, Option<FrameId>)>,
    /// Banderas `sandbox` de las pestanas que abrio un documento aislado sin
    /// `allow-popups-to-escape-sandbox`: valen para todo lo que carguen.
    sandboxed: HashMap<u64, u32>,
}

impl Windows {
    fn id(&mut self) -> u32 {
        self.next = self.next.wrapping_add(1).max(1);
        self.next
    }
}

/// HTML, "browsing context group switch required": si el documento nuevo deja el grupo.
fn leaves_group(old: (OpenerPolicy, Option<&Origin>), blank: bool, new: (OpenerPolicy, &Origin)) -> bool {
    let (was, now) = (old.0.0, new.0.0);
    if now == Coop::NoopenerAllowPopups {
        return true;
    }
    let matches = match (was, now) {
        (Coop::UnsafeNone, Coop::UnsafeNone) => true,
        (Coop::UnsafeNone, _) | (_, Coop::UnsafeNone) => false,
        _ => old.0 == new.0 && old.1.is_some_and(|o| o.same_origin(new.1)),
    };
    let popups_allowed = matches!(was, Coop::SameOriginAllowPopups | Coop::NoopenerAllowPopups);
    !(matches || blank && popups_allowed && now == Coop::UnsafeNone)
}

/// Lo que pide una llamada a `window.open`.
struct Asked {
    url: String,
    name: String,
    noopener: bool,
    referrer_policy: ReferrerPolicy,
    user_gesture: bool,
    features: Option<PopupFeatures>,
}

impl Processes {
    /// La pestana que muestra (o va a mostrar) la pagina `page`.
    pub(crate) fn tab_of(&self, page: PageId) -> Option<u64> {
        self.windows.pages.get(&page).copied()
    }

    /// La pestana `tab` muestra (o va a mostrar) la pagina `page`. La aplicacion lo dice antes de
    /// cada documento de nivel superior y al volver a una pagina de la cache.
    pub fn tab_page(&mut self, tab: u64, page: PageId) {
        self.windows.pages.insert(page, tab);
        // Al volver a una pagina de la cache, su documento ya se conoce.
        let known = self.windows.coop.get(&page).copied().zip(self.page_origin(page));
        if let Some(w) = self.windows.tabs.get(&tab).and_then(|w| self.windows.all.get_mut(w)) {
            w.page = Some(page);
            if let Some((coop, origin)) = known {
                (w.coop, w.origin, w.blank) = (coop, Some(origin), false);
            }
        }
        self.page_address_changed(page);
    }

    /// Lo que muestra la ventana de `page` ha podido cambiar (ver [`Self::window_address`]).
    pub(crate) fn page_address_changed(&mut self, page: PageId) {
        if let Some(window) = self.window_of(page) {
            self.window_address(window);
        }
    }

    /// Quien abrio la ventana `window` sabe su direccion (y lee su `location`) solo mientras
    /// muestra un documento de su mismo origen exacto; al dejar de serlo se le retira, antes de
    /// que el documento nuevo reciba nada.
    fn window_address(&mut self, window: u32) {
        let keys: Vec<_> = self.windows.keys.iter().filter(|(_, k)| k.target == Target::Window(window)).map(|(key, _)| *key).collect();
        for key in keys {
            if self.page_doc(key.0) == Some(key.1) {
                let now = self.address_for(key.0, window);
                self.tell_address(key, now);
            }
        }
    }

    /// La direccion de la ventana `window` y el renderer que la muestra, si el documento de
    /// `page` puede saberla: el mismo grupo, el mismo origen (no opaco, asi que ninguno aislado
    /// por `sandbox`), ambos de incognito o ninguno y con el mismo `crossOriginIsolated`.
    fn address_for(&self, page: PageId, window: u32) -> Option<(String, u32)> {
        let w = self.windows.all.get(&window)?;
        let (mine, shown) = (self.pages.get(&page)?, self.pages.get(&w.page?)?);
        let (a, b) = (mine.ctx.as_ref()?, shown.ctx.as_ref()?);
        let group = self.windows.all.get(&self.window_of(page)?)?.group;
        let may = group == w.group
            && !a.origin.is_opaque()
            && a.origin.same_origin(&b.origin)
            && mine.net.incognito == shown.net.incognito
            && a.isolation.capability(&a.policy) == b.isolation.capability(&b.policy);
        may.then(|| (b.url.as_str().to_string(), shown.host))
    }

    /// Dice la direccion (o que ya no la hay) a quien abrio con `key`, si ha cambiado. La paga
    /// el renderer de la ventana, que es quien la cambia; la retirada, quien la recibe.
    fn tell_address(&mut self, key: (PageId, DocumentId, u32), now: Option<(String, u32)>) {
        let Some(opened) = self.windows.keys.get_mut(&key) else { return };
        let url = now.as_ref().map(|n| n.0.as_str());
        if opened.told.as_deref() == url {
            return;
        }
        opened.told = url.map(str::to_string);
        let (page, doc) = (key.0, key.1);
        let url = url.unwrap_or_default().to_string();
        let m = ToRenderer::WindowState { page, doc, state: WindowState::Location { window: WindowRef::Popup { key: key.2 }, url } };
        match (self.pages.get(&page).map(|p| p.host), now) {
            (Some(host), Some((_, payer))) => {
                self.deliver(host, &m, Payer::Sender(payer));
            }
            _ => {
                self.send_page(page, m);
            }
        }
    }

    /// La pestana de la ventana `window` de un [`PageEvent`], si ya la tiene.
    pub fn window_tab(&self, window: u32) -> Option<u64> {
        self.windows.all.get(&window)?.tab
    }

    /// La ventana conoce a quien la abrio (no es de `noopener`).
    pub fn window_has_opener(&self, window: u32) -> bool {
        self.windows.all.get(&window).is_some_and(|w| w.opener.is_some())
    }

    /// La aplicacion creo la pestana `tab` para la ventana `window`.
    pub fn bind_window(&mut self, window: u32, tab: u64) {
        if let Some(w) = self.windows.all.get_mut(&window) {
            w.tab = Some(tab);
            self.windows.tabs.insert(tab, window);
            let flags = w.sandbox;
            self.sandbox_tab(tab, flags);
        }
    }

    /// La pestana `tab` la abrio un documento con las banderas `sandbox` `flags` (ver
    /// [`crate::PageNavigation::sandbox`]): sus documentos las heredan, salvo que ese pudiera
    /// salir de ellas.
    pub fn sandbox_tab(&mut self, tab: u64, flags: u32) {
        let flags = sandbox::inherited_by_popup(flags);
        if flags != 0 {
            self.windows.sandboxed.insert(tab, flags);
        }
    }

    /// Clave de proceso del documento de `head` en la pestana `tab`: la de
    /// [`SiteKey::for_document`], aparte tambien si es lo que impone la pestana lo que lo deja sin
    /// su origen (la abrio un marco aislado).
    pub fn tab_document_key(&self, tab: u64, head: &sillar_net::ResponseHead, incognito: bool) -> SiteKey {
        let mut key = SiteKey::for_document(&head.url, &head.headers, incognito);
        key.sandboxed |= !sandbox::allows(self.windows.sandboxed.get(&tab).copied().unwrap_or(0), sandbox::SAME_ORIGIN);
        key
    }

    /// Si el documento de `head` seguiria en el grupo de ventanas del de `page` por su politica de
    /// apertura (`Cross-Origin-Opener-Policy`).
    pub fn keeps_opener_policy(&self, page: PageId, head: &sillar_net::ResponseHead) -> bool {
        let secure = head.url.origin().is_potentially_trustworthy();
        let new = coop(&head.headers, secure);
        self.windows.coop.get(&page).copied().unwrap_or_default() == (new, isolated(new, coep(&head.headers, secure)))
    }

    /// Si los documentos de `a` y `b` tienen la misma politica de apertura.
    pub fn same_opener_policy(&self, a: PageId, b: PageId) -> bool {
        self.windows.coop.get(&a).copied().unwrap_or_default() == self.windows.coop.get(&b).copied().unwrap_or_default()
    }

    /// Las banderas `sandbox` que impone la pestana de `page` a sus documentos.
    pub(crate) fn tab_sandbox(&self, page: PageId) -> u32 {
        self.windows.pages.get(&page).map_or(0, |t| self.tab_flags(*t))
    }

    /// Las que impone la pestana `tab`.
    pub(crate) fn tab_flags(&self, tab: u64) -> u32 {
        self.windows.sandboxed.get(&tab).copied().unwrap_or(0)
    }

    /// La politica de apertura del documento de nivel superior de `top`.
    pub(crate) fn opener_policy(&self, top: PageId) -> Option<(Coop, bool)> {
        self.windows.coop.get(&top).copied()
    }

    /// Se cerro la pestana (o no llego a crearse la de la ventana).
    pub fn tab_closed(&mut self, tab: u64) {
        self.sw.forget_reserved(crate::service_workers::navigate::Slot::Tab(tab));
        self.windows.sandboxed.remove(&tab);
        self.windows.pages.retain(|_, t| *t != tab);
        if let Some(w) = self.windows.tabs.get(&tab).copied() {
            self.window_closed(w);
        }
    }

    pub fn window_closed(&mut self, window: u32) {
        self.forget_window_refs(window);
        if let Some(w) = self.windows.all.remove(&window)
            && let Some(t) = w.tab
        {
            self.windows.tabs.remove(&t);
        }
    }

    /// Quien tenia una referencia a `window` la ve cerrada y las que ella abrio se quedan sin
    /// `opener`.
    fn forget_window_refs(&mut self, window: u32) {
        self.windows.dropped.retain(|_, o| o.0 != window);
        let gone: Vec<_> = self.windows.watchers.extract_if(.., |x| x.3 == window).collect();
        for (page, doc, r, _) in gone {
            self.send_window_state(page, doc, WindowState::Closed { window: r });
        }
        let opened: Vec<u32> = self.windows.all.iter().filter(|(_, w)| w.opener.is_some_and(|o| o.0 == window)).map(|(id, _)| *id).collect();
        for id in opened {
            let Some(w) = self.windows.all.get_mut(&id) else { continue };
            w.opener = None;
            if let Some(page) = w.page
                && let Some(doc) = self.page_doc(page)
            {
                self.send_window_state(page, doc, WindowState::Closed { window: WindowRef::Opener {} });
            }
            self.tell_frames_opener(id);
        }
        // Quien sabia su direccion deja de saberla antes de olvidar con que claves la abrio.
        let told: Vec<_> = self.windows.keys.iter().filter(|(_, k)| k.target == Target::Window(window) && k.told.is_some()).map(|(key, _)| *key).collect();
        for key in told {
            self.tell_address(key, None);
        }
        self.windows.keys.retain(|_, k| k.target != Target::Window(window));
    }

    fn send_window_state(&mut self, page: PageId, doc: DocumentId, state: WindowState) {
        if self.page_doc(page) == Some(doc) {
            self.send_page(page, ToRenderer::WindowState { page, doc, state });
        }
    }

    fn page_origin(&self, page: PageId) -> Option<Origin> {
        Some(self.pages.get(&page)?.ctx.as_ref()?.origin.clone())
    }

    /// Un marco cuyo `sandbox` no deja abrir ventanas: su script lo sabe antes de pedirlo.
    pub(crate) fn window_frame_document(&mut self, page: PageId, doc: DocumentId, flags: u32) {
        let blocked = !sandbox::allows(flags, sandbox::POPUPS);
        if blocked || self.cfg.popups_without_gesture {
            let unblocked = self.cfg.popups_without_gesture;
            let state = WindowState::Context { opener: false, script_opened: false, name: String::new(), popups_blocked: blocked, unblocked };
            self.send_page(page, ToRenderer::WindowState { page, doc, state });
        }
    }

    /// Apunta los documentos que hay en la ventana `window`, que acaba de soltar `opener`.
    fn keep_dropped_opener(&mut self, window: u32, opener: (u32, Option<FrameId>)) {
        let held: Vec<_> = self.pages.keys().copied().filter(|&p| self.window_of(p) == Some(window)).filter_map(|p| Some((p, self.page_doc(p)?))).collect();
        let gone: Vec<_> = self.windows.dropped.keys().copied().filter(|k| self.page_doc(k.0) != Some(k.1)).collect();
        for k in gone {
            self.windows.dropped.remove(&k);
        }
        self.windows.dropped.extend(held.into_iter().map(|k| (k, opener)));
    }

    /// Dice al marco de `page` si su ventana superior tiene `opener`.
    pub(crate) fn tell_top_opener(&mut self, page: PageId, opener: bool) {
        if let Some(doc) = self.page_doc(page) {
            self.send_window_state(page, doc, WindowState::TopOpener { opener });
        }
    }

    pub(crate) fn top_has_opener(&self, page: PageId) -> bool {
        self.window_of(page).and_then(|w| self.windows.all.get(&w)).is_some_and(|w| w.opener.is_some())
    }

    /// La ventana `window` gano o perdio su `opener`: lo saben sus marcos.
    fn tell_frames_opener(&mut self, window: u32) {
        let Some(top) = self.windows.all.get(&window).and_then(|w| w.page) else { return };
        let frames: Vec<PageId> = self.pages.keys().copied().filter(|&p| p != top && self.top_of(p) == top).collect();
        for page in frames {
            let has = self.top_has_opener(page);
            self.tell_top_opener(page, has);
        }
    }

    pub(crate) fn page_has_opener(&self, page: PageId) -> bool {
        self.windows.all.values().any(|w| w.page == Some(page) && w.opener.is_some())
    }

    pub(crate) fn window_page_closing(&mut self, page: PageId) {
        self.windows.pages.remove(&page);
        self.windows.coop.remove(&page);
        let shown: Vec<u32> = self.windows.all.iter().filter(|(_, w)| w.page == Some(page)).map(|(id, _)| *id).collect();
        self.windows.keys.retain(|k, _| k.0 != page);
        self.windows.watchers.retain(|x| x.0 != page);
        self.windows.dropped.retain(|k, _| k.0 != page);
        for id in shown {
            if let Some(w) = self.windows.all.get_mut(&id) {
                w.page = None;
            }
            self.window_address(id);
        }
    }

    /// Ventana de la pestana en la que esta `page`, si participa en alguna relacion.
    pub(crate) fn window_of(&self, page: PageId) -> Option<u32> {
        let tab = self.windows.pages.get(&self.top_of(page))?;
        self.windows.tabs.get(tab).copied()
    }

    /// La de [`Self::window_of`], creandola si hace falta.
    fn own_window(&mut self, page: PageId) -> Option<u32> {
        if let Some(w) = self.window_of(page) {
            return Some(w);
        }
        let top = self.top_of(page);
        let tab = *self.windows.pages.get(&top)?;
        if self.windows.all.len() >= MAX_WINDOWS {
            return None;
        }
        let id = self.windows.id();
        let coop = self.windows.coop.get(&top).copied().unwrap_or_default();
        let origin = self.page_origin(top);
        let name = String::new();
        let w = Win {
            asleep: None,
            tab: Some(tab),
            page: Some(top),
            group: id,
            opener: None,
            name,
            script_opened: false,
            coop,
            sandbox: 0,
            origin,
            blank: false,
            apart: false,
            picture: false,
        };
        self.windows.all.insert(id, w);
        self.windows.tabs.insert(tab, id);
        Some(id)
    }

    /// Un documento de nivel superior va a cargarse en `page`. `inherited`: la politica de
    /// apertura de quien lo pidio, en vez de la de sus cabeceras (un `about:blank`).
    pub(crate) fn window_document(&mut self, page: PageId, doc: DocumentId, origin: &Origin, headers: &Headers, secure: bool, inherited: Option<(Coop, bool)>) {
        let new = inherited.unwrap_or_else(|| {
            let new = coop(headers, secure);
            (new, isolated(new, coep(headers, secure)))
        });
        self.windows.coop.insert(page, new);
        let unblocked = self.cfg.popups_without_gesture;
        let popups_blocked = !sandbox::allows(self.frame_sandbox(page), sandbox::POPUPS);
        let Some(id) = self.window_of(page) else {
            if unblocked || popups_blocked {
                let state = WindowState::Context { opener: false, script_opened: false, name: String::new(), popups_blocked, unblocked };
                self.send_page(page, ToRenderer::WindowState { page, doc, state });
            }
            return;
        };
        let Some(w) = self.windows.all.get(&id) else { return };
        if leaves_group((w.coop, w.origin.as_ref()), w.blank, (new, origin)) {
            self.forget_window_refs(id);
            let group = self.windows.id();
            if let Some(w) = self.windows.all.get_mut(&id) {
                (w.group, w.opener, w.script_opened) = (group, None, false);
                w.name.clear();
            }
        }
        let Some(w) = self.windows.all.get_mut(&id) else { return };
        (w.coop, w.origin, w.blank, w.page) = (new, Some(origin.clone()), false, Some(page));
        let state = WindowState::Context { opener: w.opener.is_some(), script_opened: w.script_opened, name: w.name.clone(), popups_blocked, unblocked };
        // Antes del documento: sus scripts lo ven desde el principio.
        self.send_page(page, ToRenderer::WindowState { page, doc, state });
    }

    /// La pagina a la que apunta una referencia a otra ventana, si `page` puede alcanzarla.
    pub(crate) fn window_ref_page(&self, page: PageId, r: &WindowRef) -> Option<PageId> {
        match self.window_ref(page, r)? {
            Target::Window(w) => self.windows.all.get(&w)?.page,
            Target::Frame(f) => self.frame_page(f),
        }
    }

    fn window_ref(&self, page: PageId, r: &WindowRef) -> Option<Target> {
        let own = self.window_of(page);
        let target = match r {
            // Desde un marco es el `opener` de su ventana superior (`top.opener`).
            WindowRef::Opener {} => {
                let now = self.windows.all.get(&own?)?.opener;
                let (w, frame) = now.or_else(|| self.windows.dropped.get(&(page, self.page_doc(page)?)).copied())?;
                frame.map_or(Target::Window(w), Target::Frame)
            }
            WindowRef::Popup { key } => self.windows.keys.get(&(page, self.page_doc(page)?, *key))?.target,
            // Solo las que el navegador le dio como `source` de un mensaje: el numero no basta.
            WindowRef::Window { id } => {
                let doc = self.page_doc(page)?;
                self.windows.watchers.iter().any(|x| x.0 == page && x.1 == doc && x.2 == *r).then_some(Target::Window(*id))?
            }
            _ => return None,
        };
        // Lo que dejo el grupo ya no se alcanza.
        let other = match target {
            Target::Window(w) => w,
            Target::Frame(f) => self.window_of(self.frame_page(f)?)?,
        };
        let group = |w: u32| self.windows.all.get(&w).map(|w| w.group);
        (group(own?) == group(other)).then_some(target)
    }

    /// Las paginas superiores de las otras ventanas cuyos documentos pueden compartir agente con
    /// los de la ventana de `page`.
    pub(crate) fn agent_windows(&self, page: PageId) -> Vec<PageId> {
        let own = self.window_of(page);
        let Some(w) = own.and_then(|w| self.windows.all.get(&w)).filter(|w| !w.apart) else { return Vec::new() };
        let others = self.windows.all.iter().filter(|(id, o)| Some(**id) != own && o.group == w.group && !o.apart);
        let mut pages: Vec<PageId> = others.filter_map(|(_, o)| o.page).collect();
        pages.sort_unstable();
        pages
    }

    /// El `opener` del documento de `page` y las ventanas que abrio, con la pagina que muestran.
    fn window_links(&self, page: PageId) -> Vec<(WindowRef, PageId)> {
        let Some(doc) = self.page_doc(page) else { return Vec::new() };
        let popups = self.windows.keys.keys().filter(|k| k.0 == page && k.1 == doc).map(|k| WindowRef::Popup { key: k.2 });
        let refs = std::iter::once(WindowRef::Opener {}).chain(popups);
        refs.filter_map(|r| self.window_ref_page(page, &r).map(|p| (r, p))).collect()
    }

    /// Dice que ventanas muestran paginas del agente: a `page` las suyas (`own`), o a los demas
    /// documentos del agente las que muestran `page`.
    pub(crate) fn tell_members(&mut self, page: PageId, own: bool) {
        let Some(agent) = self.agent_of(page) else { return };
        let others: Vec<PageId> = self.pages.keys().copied().filter(|&p| p != page && self.agent_of(p) == Some(agent)).collect();
        for other in others {
            let (to, about) = if own { (page, other) } else { (other, page) };
            let Some(doc) = self.page_doc(to) else { continue };
            for (window, member) in self.window_links(to) {
                if member == about {
                    self.send_window_state(to, doc, WindowState::Member { window, page: member });
                }
            }
        }
    }

    /// El agente del documento de `page` tiene documentos de otra pestana: no se puede congelar.
    pub fn agent_in_other_window(&self, page: PageId) -> bool {
        let agent = self.agent_of(page);
        let top = self.top_of(page);
        agent.is_some() && self.pages.keys().any(|&p| self.agent_of(p) == agent && self.top_of(p) != top)
    }

    /// Los documentos de `a` y `b` van en el mismo proceso: si se cierra uno, tambien el otro.
    pub fn same_renderer(&self, a: PageId, b: PageId) -> bool {
        let host = |p: PageId| self.pages.get(&p).map(|x| x.host);
        host(a).is_some() && host(a) == host(b)
    }

    /// Si `a` y `b` estan en ventanas del mismo grupo.
    pub(crate) fn same_group(&self, a: PageId, b: PageId) -> bool {
        let group = |p: PageId| self.window_of(p).and_then(|w| self.windows.all.get(&w)).map(|w| w.group);
        group(a).zip(group(b)).is_some_and(|(x, y)| x == y)
    }

    /// Como ve el documento de `to` a `from`, que esta en otra ventana; `None` si estan en la
    /// misma o no se conocen.
    pub(crate) fn window_source(&mut self, from: PageId, to: PageId) -> Option<WindowRef> {
        let (sender, receiver) = (self.window_of(from)?, self.window_of(to)?);
        if sender == receiver {
            return None;
        }
        let frame = self.frame_id(from);
        if self.windows.all.get(&receiver)?.opener == Some((sender, frame)) {
            return Some(WindowRef::Opener {});
        }
        let doc = self.page_doc(to)?;
        let mine = frame.map_or(Target::Window(sender), Target::Frame);
        let key = self.windows.keys.iter().filter(|(k, v)| k.0 == to && k.1 == doc && v.target == mine).map(|(k, _)| k.2).min();
        let r = match (key, frame) {
            (Some(key), _) => WindowRef::Popup { key },
            (None, Some(id)) => return Some(WindowRef::Frame { id }),
            (None, None) => WindowRef::Window { id: sender },
        };
        self.watch(to, doc, r.clone(), sender);
        Some(r)
    }

    /// Apunta lo que nombra una clave; los documentos que ya no estan dejan sitio y, lleno, no
    /// se apunta mas.
    fn remember(&mut self, key: (PageId, DocumentId, u32), target: Target) {
        if self.windows.keys.len() >= MAX_REFS {
            let gone: Vec<_> = self.windows.keys.keys().copied().filter(|k| self.page_doc(k.0) != Some(k.1)).collect();
            for k in gone {
                self.windows.keys.remove(&k);
            }
        }
        if self.windows.keys.len() < MAX_REFS {
            self.windows.keys.insert(key, Opened { target, told: None });
        }
    }

    fn watch(&mut self, page: PageId, doc: DocumentId, r: WindowRef, window: u32) {
        let entry = (page, doc, r, window);
        if self.windows.watchers.contains(&entry) {
            return;
        }
        if self.windows.watchers.len() >= MAX_REFS {
            let current: HashMap<PageId, DocumentId> = self.windows.watchers.iter().filter_map(|x| Some((x.0, self.page_doc(x.0)?))).collect();
            self.windows.watchers.retain(|x| current.get(&x.0) == Some(&x.1));
        }
        if self.windows.watchers.len() < MAX_REFS {
            self.windows.watchers.push(entry);
        }
    }

    /// Una ventana del grupo de `id` que se llama `name`.
    pub(crate) fn named_window(&self, page: PageId, name: &str) -> Option<u32> {
        if name.is_empty() {
            return None;
        }
        let group = self.windows.all.get(&self.window_of(page)?)?.group;
        self.windows.all.iter().filter(|(_, w)| w.group == group && w.name == name).map(|(id, _)| *id).min()
    }

    /// `true` si el documento de `page` puede navegar la ventana `target`: la abrio, la abrieron
    /// desde ella o es de su origen.
    pub(crate) fn may_navigate(&self, page: PageId, target: u32) -> bool {
        let Some(own) = self.window_of(page) else { return false };
        let (Some(a), Some(b)) = (self.windows.all.get(&own), self.windows.all.get(&target)) else { return false };
        if a.group != b.group {
            return false;
        }
        // Un marco cualquiera de la ventana no hereda lo que puede ella: solo quien la abrio,
        // el documento superior que lo contiene, o quien es de su origen.
        let top = self.top_of(page) == page;
        // Uno aislado, solo su propia ventana y las que abrio el.
        if self.frame_sandbox(page) & sandbox::ON != 0 {
            return own == target && top || b.opener == Some((own, self.frame_id(page)));
        }
        own == target && top
            || b.opener.is_some_and(|o| o.0 == own && (top || o.1 == self.frame_id(page)))
            || top && a.opener.is_some_and(|o| o.0 == target)
            || self.page_origin(page).zip(b.origin.as_ref()).is_some_and(|(x, y)| x.same_origin(y))
    }

    pub(crate) fn window_refs(&self, page: PageId, r: &WindowRef) -> Option<u32> {
        match self.window_ref(page, r)? {
            Target::Window(w) => Some(w),
            Target::Frame(_) => None,
        }
    }

    pub(crate) fn window_frame_ref(&self, page: PageId, r: &WindowRef) -> Option<FrameId> {
        match self.window_ref(page, r)? {
            Target::Frame(f) => Some(f),
            Target::Window(_) => None,
        }
    }

    /// `window.open`: lo que pide el documento de `page`, con las reglas del navegador. Devuelve
    /// la ventana o el marco que queda a su alcance.
    fn script_open(&mut self, page: PageId, asked: Asked, out: &mut Vec<PageEvent>) -> Option<Target> {
        let Asked { url, name, noopener, referrer_policy, user_gesture, features } = asked;
        let name = name.as_str();
        // Sin direccion (`window.open()`) no hay adonde navegar una ventana que ya existe.
        let asks_nothing = url.is_empty();
        let url = Url::parse(if asks_nothing { "about:blank" } else { &url }).ok()?;
        let blank = crate::Inherited::is_blank(&url);
        let local = self.pages.get(&page).and_then(|p| p.ctx.as_ref()).and_then(|c| c.local_target(&url));
        if !blank && !matches!(url.scheme(), "http" | "https") && local.is_none() {
            return None;
        }
        let top = self.top_of(page);
        let flags = self.frame_sandbox(page);
        let referrer = self.referrer_source(page);
        let p = self.pages.get_mut(&page)?;
        let ctx = p.ctx.as_ref()?;
        if !sandbox::allows(flags, sandbox::POPUPS) {
            push_console(p, format!("{}: sandbox sin allow-popups", crate::strings::NAV_BLOCKED_FRAME));
            return None;
        }
        // La flotante de documento: en blanco, de un documento superior seguro sin `sandbox`, con un
        // gesto de verdad que no haya abierto otra ventana y nunca desde otra flotante.
        if features.as_ref().is_some_and(|f| f.picture.is_some()) {
            let pictured = self.windows.pages.get(&page).and_then(|t| self.windows.all.get(self.windows.tabs.get(t)?)).is_some_and(|w| w.picture);
            let gesture = user_gesture && p.popup_input != p.last_input && p.last_input.is_some_and(|t| t.elapsed() < self.cfg.user_activation);
            if !(self.cfg.document_pip && blank && top == page && flags == 0 && gesture && !pictured && ctx.origin.is_potentially_trustworthy()) {
                return None;
            }
        }
        let unblocked = self.cfg.popups_without_gesture;
        let gesture = unblocked || user_gesture && p.last_input.is_some_and(|t| t.elapsed() < self.cfg.user_activation);
        let check = crate::csp::form_action(false, &p.tree.csp, &url, ctx).ok()?;
        let disposition = if features.is_some() { Disposition::NewPopup } else { Disposition::NewForegroundTab };
        let nav = (!blank).then(|| PageNavigation {
            referrer: referrer.unwrap_or_else(|| ctx.url.clone()),
            url: url.clone(),
            initiator: ctx.origin.clone(),
            referrer_policy: broker::referrer_policy(referrer_policy),
            method: "GET".into(),
            body: None,
            content_type: None,
            disposition,
            user_gesture: gesture,
            replace: false,
            form_check: check,
            sandbox: flags,
            inherited: None,
            local,
        });
        // Un nombre que ya existe: se navega lo que lo lleva, sin abrir nada.
        if !noopener && !name.is_empty() && !name.eq_ignore_ascii_case("_blank") {
            if let Some(f) = self.find_named(top, name) {
                if !blank {
                    self.on_navigate_frame(
                        page,
                        None,
                        name,
                        url.as_str(),
                        "GET".into(),
                        None,
                        None,
                        (None, user_gesture, false, false, false, referrer_policy),
                        out,
                    );
                }
                return Some(Target::Frame(f));
            }
            if let Some(w) = self.named_window(page, name).filter(|w| self.may_navigate(page, *w)) {
                // Una ventana que ya esta si va a `about:blank`; la nueva ya lo muestra.
                let nav = nav.or_else(|| (!asks_nothing).then(|| self.blank_navigation(page, url.clone(), gesture, flags)).flatten());
                let nav = nav.map(|n| Box::new(PageNavigation { disposition: Disposition::CurrentTab, ..n }));
                out.push(PageEvent::Window { page: top, window: w, nav, features: None });
                return Some(Target::Window(w));
            }
        }
        // Una pulsacion, una ventana.
        let p = self.pages.get_mut(&page)?;
        if !unblocked && (!gesture || p.popup_input == p.last_input) {
            if !blank {
                out.push(PageEvent::PopupBlocked { page: top, url, sandbox: sandbox::inherited_by_popup(flags) });
            }
            return None;
        }
        p.popup_input = p.last_input;
        for peer in self.picture_peers(page) {
            if let Some(q) = self.pages.get_mut(&peer) {
                q.popup_input = q.last_input;
            }
        }
        let p = self.pages.get_mut(&page)?;
        if !p.net.incognito
            && !blank
            && let Some(ctx) = p.ctx.as_ref()
        {
            self.scripts.visited(ctx, &url);
        }
        self.open_window(page, name, noopener, nav, features, out).map(Target::Window)
    }

    /// Apunta lo que hereda una ventana recien abierta, si la abrio un documento superior sin
    /// `sandbox`: solo ese puede crear su documento inicial antes de que cargue.
    fn may_sleep(&mut self, window: u32, (page, doc, key): (PageId, DocumentId, u32), url: Url) {
        if self.top_of(page) != page || self.frame_sandbox(page) != 0 {
            return;
        }
        let Some(inherited) = self.inheritance(page).filter(|i| !i.origin().is_opaque()) else { return };
        let own = self.window_of(page);
        if let Some(w) = self.windows.all.get_mut(&window)
            && w.tab.is_none()
            && w.asleep.is_none()
            && w.opener.map(|o| (Some(o.0), o.1)) == Some((own, None))
        {
            w.asleep = Some(Asleep { page, doc, key, url, inherited, woken: false });
        }
    }

    /// El documento de `page` creo el de la emergente que llama `key`: se carga en su pestana el
    /// `about:blank` que se lo queda. Solo la que este documento abrio asi, y una vez.
    fn wake_popup(&mut self, page: PageId, key: u32, out: &mut Vec<PageEvent>) {
        let Some(doc) = self.page_doc(page) else { return };
        let Some(Target::Window(window)) = self.windows.keys.get(&(page, doc, key)).map(|o| o.target) else { return };
        let Some(a) = self.windows.all.get_mut(&window).and_then(|w| w.asleep.as_mut()) else { return };
        // La que va a una direccion no carga nada para el: se queda en quien la abrio.
        if (a.page, a.doc, a.key) != (page, doc, key) || !crate::Inherited::is_blank(&a.url) || std::mem::replace(&mut a.woken, true) {
            return;
        }
        let (url, inherited) = (a.url.clone(), a.inherited.clone());
        let Some(nav) = self.blank_navigation(page, url, false, 0) else { return };
        let nav = Box::new(PageNavigation { inherited: Some(inherited), ..nav });
        out.push(PageEvent::Window { page, window, nav: Some(nav), features: None });
    }

    /// El proximo documento de `page` es el primero de una ventana que se abrio yendo a una
    /// direccion, cuyo `about:blank` inicial tiene quien la abrio.
    pub(crate) fn follows_initial_document(&self, page: PageId) -> bool {
        let own = self.window_of(page).and_then(|w| self.windows.all.get(&w));
        own.and_then(|w| w.asleep.as_ref()).is_some_and(|a| !crate::Inherited::is_blank(&a.url))
    }

    /// El documento ya creado que le toca a la pagina `page`, que carga uno con lo heredado
    /// `loads`: (pagina que lo tiene, clave). Se da una vez, y solo si quien lo creo sigue ahi.
    pub(crate) fn take_adoption(&mut self, page: PageId, loads: Option<&std::sync::Arc<crate::Inherited>>) -> Option<(PageId, u32)> {
        let window = self.window_of(page)?;
        let a = self.windows.all.get_mut(&window)?.asleep.take()?;
        let here = |p: PageId| self.pages.get(&p).map(|p| p.host);
        if a.woken && loads.is_some_and(|i| std::sync::Arc::ptr_eq(i, &a.inherited)) && self.page_doc(a.page) == Some(a.doc) && here(a.page) == here(page) {
            return Some((a.page, a.key));
        }
        // Carga otra cosa (la llevo el usuario, o la red): ya no tendra documento inicial, y el
        // que quien la abrio ya creo se descarga.
        self.send_window_state(a.page, a.doc, WindowState::Location { window: WindowRef::Popup { key: a.key }, url: String::new() });
        None
    }

    /// La pagina `page` se quedo con el documento que creo `opener` (que la llama `key`): si es
    /// su ventana flotante, ya la tiene.
    pub(crate) fn pictured(&mut self, page: PageId, (opener, key): (PageId, u32)) {
        let flies = self.window_of(page).and_then(|w| self.windows.all.get(&w)).is_some_and(|w| w.picture);
        if let Some(doc) = self.page_doc(opener).filter(|_| flies) {
            self.send_window_state(opener, doc, WindowState::Pictured { window: WindowRef::Popup { key } });
        }
    }

    /// Las que comparten con `page` la activacion del usuario: su ventana flotante de documento
    /// o la pagina que la pidio.
    pub(crate) fn picture_peers(&self, page: PageId) -> Vec<PageId> {
        let Some(own) = self.window_of(self.top_of(page)) else { return Vec::new() };
        let all = &self.windows.all;
        let pairs = all.iter().filter(|(_, w)| w.picture).filter_map(|(id, w)| Some((*id, w.opener?.0, w.page)));
        pairs.filter_map(|(id, opener, page)| if id == own { all.get(&opener)?.page } else { page.filter(|_| opener == own) }).collect()
    }

    /// La pagina `page` no puede cargar el documento que se creo para ella: quien lo creo ve la
    /// ventana cerrada.
    pub(crate) fn refuse_adoption(&mut self, page: PageId) {
        let Some(window) = self.window_of(page) else { return };
        // La de una que va a una direccion sigue: el documento puede cargarse en otro proceso.
        let taken = self.windows.all.get_mut(&window).and_then(|w| w.asleep.take_if(|a| a.woken || crate::Inherited::is_blank(&a.url)));
        let Some(a) = taken.filter(|a| a.woken) else { return };
        self.send_window_state(a.page, a.doc, WindowState::Closed { window: WindowRef::Popup { key: a.key } });
    }

    /// La ventana `window` sigue en el documento inicial que creo quien la abrio.
    pub(crate) fn shows_initial_document(&self, window: u32) -> bool {
        let page = self.windows.all.get(&window).and_then(|w| w.page);
        page.and_then(|p| self.pages.get(&p)).is_some_and(|p| p.initial_document)
    }

    /// La navegacion a `about:blank` que pide `window.open` en una ventana que ya esta.
    fn blank_navigation(&self, page: PageId, url: Url, user_gesture: bool, flags: u32) -> Option<PageNavigation> {
        let inherited = self.inheritance(page)?;
        let ctx = self.pages.get(&page)?.ctx.as_ref()?;
        Some(PageNavigation {
            referrer: ctx.url.clone(),
            url,
            initiator: inherited.origin().clone(),
            referrer_policy: None,
            method: "GET".into(),
            body: None,
            content_type: None,
            disposition: Disposition::CurrentTab,
            user_gesture,
            replace: false,
            form_check: None,
            sandbox: flags,
            inherited: Some(inherited),
            local: None,
        })
    }

    /// HTML, "window open steps": `window.open` sin `noopener` deja como `opener` de la ventana
    /// que devuelve a quien llama, tambien si ya existia (por su nombre).
    fn take_opener(&mut self, page: PageId, window: u32) {
        let Some(own) = self.window_of(page) else { return };
        let opener = Some((own, self.frame_id(page)));
        let Some(w) = self.windows.all.get_mut(&window).filter(|w| w.opener != opener) else { return };
        w.opener = opener;
        let (shown, script_opened) = (w.page, w.script_opened);
        self.tell_frames_opener(window);
        // La ventana: tiene `opener`, quiza otro, y quiza de su agente.
        if let Some((shown, doc)) = shown.and_then(|p| Some((p, self.page_doc(p)?))) {
            let unblocked = self.cfg.popups_without_gesture;
            let popups_blocked = !sandbox::allows(self.frame_sandbox(shown), sandbox::POPUPS);
            let state = WindowState::Context { opener: true, script_opened, name: String::new(), popups_blocked, unblocked };
            self.send_window_state(shown, doc, state);
            self.tell_members(shown, true);
        }
        // Quienes tienen una referencia a ella: si `popup.opener` sigue siendo su ventana.
        let holders: Vec<_> = self.windows.keys.iter().filter(|(_, k)| k.target == Target::Window(window)).map(|(key, _)| *key).collect();
        for (holder, doc, key) in holders {
            let state = WindowState::Opened { window: WindowRef::Popup { key }, mine: holder == page };
            self.send_window_state(holder, doc, state);
        }
    }

    /// Abre (o reutiliza) una ventana para el documento de `page`. `nav` es `None` para
    /// `about:blank`. Devuelve la ventana.
    pub(crate) fn open_window(
        &mut self,
        page: PageId,
        name: &str,
        noopener: bool,
        nav: Option<PageNavigation>,
        features: Option<PopupFeatures>,
        out: &mut Vec<PageEvent>,
    ) -> Option<u32> {
        let top = self.top_of(page);
        let own = self.own_window(page)?;
        if self.windows.all.values().filter(|w| w.opener.is_some_and(|o| o.0 == own)).count() >= MAX_POPUPS || self.windows.all.len() >= MAX_WINDOWS {
            return None;
        }
        let id = self.windows.id();
        let frame = self.frame_id(page);
        let parent = self.windows.all.get(&own)?;
        let (group, coop) = (if noopener { id } else { parent.group }, self.windows.coop.get(&top).copied().unwrap_or_default());
        let w = Win {
            tab: None,
            page: None,
            group,
            opener: (!noopener).then_some((own, frame)),
            name: if name.eq_ignore_ascii_case("_blank") { String::new() } else { name.to_string() },
            script_opened: true,
            coop,
            sandbox: sandbox::inherited_by_popup(self.frame_sandbox(page)),
            origin: self.page_origin(page),
            blank: true,
            apart: parent.apart || self.frame_sandbox(page) & sandbox::ON != 0,
            asleep: None,
            picture: features.as_ref().is_some_and(|f| f.picture.is_some()),
        };
        self.windows.all.insert(id, w);
        out.push(PageEvent::Window { page: top, window: id, nav: nav.map(Box::new), features });
        Some(id)
    }

    /// `opener = null` en la ventana `window`.
    fn disown(&mut self, window: u32) {
        if let Some(opener) = self.windows.all.get_mut(&window).and_then(|w| w.opener.take()) {
            self.keep_dropped_opener(window, opener);
            self.tell_frames_opener(window);
        }
    }

    pub(crate) fn on_window_op(&mut self, page: PageId, op: WindowOp, out: &mut Vec<PageEvent>) {
        match op {
            WindowOp::Open { key, url, name, features, noopener, referrer_policy, user_gesture } => {
                let Some(doc) = self.page_doc(page) else { return };
                let first = Url::parse(if url.is_empty() { "about:blank" } else { &url }).ok();
                let target = self.script_open(page, Asked { url, name, noopener, referrer_policy, user_gesture, features }, out);
                if let (Some(url), Some(Target::Window(w)), false) = (first, target, noopener) {
                    self.may_sleep(w, (page, doc, key), url);
                }
                let r = WindowRef::Popup { key };
                match target {
                    Some(t) if !noopener => {
                        self.remember((page, doc, key), t);
                        // Una que ya esta en el agente (la que se pide por su nombre).
                        self.tell_members(page, true);
                        if let Target::Window(w) = t {
                            self.take_opener(page, w);
                            self.watch(page, doc, r, w);
                            // Una que ya muestra algo (la que se pide por su nombre).
                            self.window_address(w);
                        }
                    }
                    Some(_) => {}
                    None => self.send_window_state(page, doc, WindowState::Closed { window: r }),
                }
            }
            WindowOp::Close { target } => {
                // Otro documento del agente cierra la pestana (nombra a su documento superior):
                // es como si lo hiciera ese, y solo si el `sandbox` de quien llama le deja
                // navegarla.
                let (page, target) = match target {
                    Some(r @ WindowRef::Member { .. }) => {
                        let flags = self.frame_sandbox(page);
                        let may = sandbox::allows(flags, sandbox::TOP_NAVIGATION)
                            || flags & sandbox::TOP_NAVIGATION_BY_USER != 0 && self.recent_input(page).is_some();
                        let top = self.top_of(page);
                        if !may || self.resolve(page, &r) != Some(top) {
                            return;
                        }
                        (top, None)
                    }
                    other => (page, other),
                };
                let id = match &target {
                    None if self.top_of(page) == page => self.window_of(page),
                    None => None,
                    Some(r) => self.window_refs(page, r),
                };
                let own = self.window_of(page);
                let allowed = |w: &Win| w.script_opened && (target.is_none() || w.opener.is_some_and(|o| Some(o.0) == own));
                if let Some(id) = id.filter(|id| self.windows.all.get(id).is_some_and(allowed)) {
                    // Cerrada, su documento ya no pide pagina.
                    if let Some(w) = self.windows.all.get_mut(&id) {
                        w.asleep = None;
                    }
                    out.push(PageEvent::CloseWindow { page: self.top_of(page), window: id });
                }
            }
            WindowOp::FocusSelf {} => self.request_focus(page, page, out),
            // Solo una ventana que abrio un script, y lo pide su documento superior.
            WindowOp::Place { resize, relative, x, y } => {
                if self.top_of(page) == page
                    && let Some(window) = self.window_of(page).filter(|id| self.windows.all.get(id).is_some_and(|w| w.script_opened))
                {
                    out.push(PageEvent::PlaceWindow { page, window, resize, relative, x, y });
                }
            }
            WindowOp::Focus { target } => {
                // Otra ventana pide la pulsacion; un marco de la pestana, las reglas del foco.
                if let Some(id) = self.window_refs(page, &target) {
                    // De las otras, solo la que abrio este documento.
                    if matches!(target, WindowRef::Popup { .. }) && self.recent_input(page).is_some() {
                        out.push(PageEvent::FocusWindow { page: self.top_of(page), window: id });
                    }
                } else if let Some(to) = self.resolve(page, &target) {
                    self.request_focus(page, to, out);
                }
            }
            WindowOp::Materialize { key } => self.wake_popup(page, key, out),
            WindowOp::Disown {} => {
                if self.top_of(page) == page
                    && let Some(window) = self.window_of(page)
                {
                    self.disown(window);
                }
            }
            // De las que abrio este documento, la de un inicial que no tiene pagina.
            WindowOp::DisownPopup { key } => {
                let Some(doc) = self.page_doc(page) else { return };
                if let Some(Target::Window(window)) = self.windows.keys.get(&(page, doc, key)).map(|o| o.target)
                    && self.windows.all.get(&window).and_then(|w| w.opener).is_some_and(|o| Some(o.0) == self.window_of(page))
                {
                    self.disown(window);
                    // Si ya llego su documento, aun cree tenerlo.
                    let shown = self.windows.all.get(&window).and_then(|w| w.page);
                    if let Some((shown, doc)) = shown.and_then(|p| Some((p, self.page_doc(p)?))) {
                        self.send_window_state(shown, doc, WindowState::Closed { window: WindowRef::Opener {} });
                    }
                }
            }
        }
    }
}
