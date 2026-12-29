//! Lo que la sesion guarda de cada pestana ademas de su direccion: su atras y adelante (con
//! `history.state` y el desplazamiento) y su `sessionStorage`. El segundo lo guarda el
//! navegador mientras la pestana vive, para que cambiar de sitio (y de proceso) no lo pierda.
//! A disco solo van con «continuar donde lo dejaste», cifrados, nunca los de incognito ni lo
//! que las paginas guardaron de sitios cuyos datos se borran al salir.

use crate::app::App;
use crate::app::tab::{Entry, Tab, Transition};
use crate::app::window::BrowserWindow;
use crate::history::marcos::{Wanted, frames_for_disk, run_from_disk};
use crate::profile::{self, Profile, SessionArea, SessionAsked, SessionBack, SessionEntry, SessionForm, SessionFrames, SessionScroll, SessionTab};
use crate::storage::LocalStorage;
use sillar_host::Asked;
use sillar_host::frame_forms::{self, FrameForm};
use sillar_net::{AddressSpace, ReferrerPolicy};
use sillar_profile::form_privacy;
use sillar_protocol::{Bytes, limits};
use sillar_url::{Origin, Url};
use std::sync::Arc;

/// Entradas del historial que se guardan a cada lado de la actual (como Chrome).
const SAVED_AROUND: usize = 6;
/// Bytes que se guardan como mucho del historial de todas las pestanas.
const MAX_SAVED_HISTORY: usize = 16 << 20;
/// Bytes que se guardan como mucho de las entradas de los marcos, de todas.
const MAX_SAVED_FRAMES: usize = 4 << 20;
/// Bytes que se guardan como mucho de lo escrito en formularios, de todas.
const MAX_SAVED_FORMS: usize = 4 << 20;

/// Bytes que se guardan como mucho de una pestana y de todas. Un origen que no quepa entero no se
/// guarda.
const MAX_SAVED_TAB: usize = 5 << 20;
const MAX_SAVED: usize = 16 << 20;

/// Lo que habia de una pestana al guardar: mientras no cambie, el archivo no se rehace.
#[derive(PartialEq, Eq)]
struct Stamp {
    window: u32,
    tab: u32,
    id: u64,
    url: String,
    version: u64,
    origins: Vec<String>,
}

/// Lo que habia del atras y adelante de una pestana al guardarlo.
#[derive(PartialEq, Eq)]
struct BackStamp {
    window: u32,
    tab: u32,
    id: u64,
    version: u64,
    index: Option<usize>,
    /// Que entradas de las que se guardan son de sitios cuyo estado no se guarda.
    forgotten: u16,
}

/// Las marcas de lo que hay escrito en disco de las pestanas.
#[derive(Default)]
pub(crate) struct Written {
    storage: Vec<Stamp>,
    back: Vec<BackStamp>,
    scrolls: Vec<u64>,
    forms: Vec<u64>,
}

/// Lo que hay que escribir del historial de las pestanas (`None`: no ha cambiado) y las marcas
/// que valdran una vez escrito.
struct Pending {
    stamps: Vec<BackStamp>,
    scrolls: Vec<u64>,
    forms: Vec<u64>,
    back: Option<(Vec<SessionBack>, Vec<SessionFrames>)>,
    moved: Option<Vec<SessionScroll>>,
    typed: Option<Vec<SessionForm>>,
}

impl Written {
    /// El archivo de formularios ya no es el que dicen las marcas.
    pub(crate) fn forget_forms(&mut self) {
        self.forms.clear();
    }

    // Lo que no se pueda escribir (disco lleno, archivo ocupado) se queda sin marcar, y asi se
    // reintenta en la siguiente vuelta.
    fn write_history(&mut self, profile: &mut Profile, pending: Pending) {
        let back = pending.back.is_none_or(|(b, frames)| profile.save_session_history(&b, &frames));
        let moved = pending.moved.is_none_or(|m| profile.save_session_scroll(&m));
        let typed = pending.typed.is_none_or(|t| profile.save_session_forms(&t));
        if back {
            self.back = pending.stamps;
            if moved {
                self.scrolls = pending.scrolls;
            }
        }
        if typed {
            self.forms = pending.forms;
        } else {
            self.forms.clear();
        }
    }

    fn write_storage(&mut self, profile: &mut Profile, stamps: Vec<Stamp>, areas: &[SessionArea]) {
        if profile.save_session_storage(areas) {
            self.storage = stamps;
        }
    }
}

/// Lo guardado de las pestanas, mientras se restauran.
pub(crate) struct SavedTabs {
    storage: Vec<SessionArea>,
    history: Vec<SessionBack>,
    frames: Vec<SessionFrames>,
    scrolls: Vec<SessionScroll>,
    forms: Vec<SessionForm>,
}

impl SavedTabs {
    /// Devuelve a `tab`, la `index` de la ventana `window` de la sesion guardada, su historial y su
    /// `sessionStorage`. Lo de otra direccion no es suyo (una version anterior puede haber
    /// cambiado la sesion sin tocar lo demas).
    pub(crate) fn restore(&self, tab: &mut Tab, window: usize, index: usize, saved: &SessionTab, url: &Url) {
        let same = |w: u32, t: u32, u: &str| w as usize == window && t as usize == index && u == saved.url;
        if let Some(a) = self.storage.iter().find(|a| same(a.window, a.tab, &a.url)) {
            tab.storage.load(a.items.iter().map(|(o, (k, v))| (String::new(), o.clone(), k.clone(), v.clone())).collect());
        }
        let back = self.history.iter().find(|b| same(b.window, b.tab, &b.url));
        let back = back.filter(|b| b.current as usize <= 2 * SAVED_AROUND);
        let back = back.filter(|b| b.entries.get(b.current as usize).is_some_and(|e| e.url == saved.url));
        let Some(b) = back else {
            let mut entry = Entry { url: url.clone(), title: saved.title.clone(), favicon: None, post: false, doc: None, state: Default::default() };
            entry.state.asked = Some(Arc::new(Asked::unknown()));
            return tab.commit_entry(entry, Transition::Generated, false);
        };
        let mut current = 0;
        // Donde queda cada entrada guardada que tiene entradas de marcos.
        let mut framed = Vec::new();
        for (k, e) in b.entries.iter().enumerate().take(2 * SAVED_AROUND + 1) {
            let Ok(url) = Url::parse(&e.url) else { continue };
            if k == b.current as usize {
                current = tab.entries.len();
            }
            tab.commit_entry(entry_from(e, url), Transition::Generated, false);
            if let Some(f) = self.frames.iter().find(|f| same(f.window, f.tab, &f.url) && f.entry as usize == k) {
                framed.push((tab.entries.len() - 1, f));
            }
            // Restaurar no es volver a visitarla.
            if let Some(restored) = tab.entries.last_mut() {
                restored.state.visited = e.visited;
                let mine = |f: &&SessionForm| same(f.window, f.tab, &f.tab_url) && f.key == e.key && f.form.is_valid();
                let top = self.forms.iter().filter(mine).find(|f| f.frame.is_empty() && f.form.url == e.url);
                restored.state.form = top.map(|f| Arc::new(f.form.clone()));
                for f in self.forms.iter().filter(mine).filter(|f| !f.frame.is_empty()) {
                    frame_forms::keep(&mut restored.state.frames, FrameForm { path: f.frame.clone(), form: f.form.clone() }, false);
                }
            }
        }
        // De la ultima a la primera: lo que se inserta no mueve las que faltan.
        for (at, saved) in framed.into_iter().rev() {
            let steps = run_from_disk(&saved.steps, saved.entry as usize);
            let (Some(entry), Some(mine)) = (tab.entries.get(at).cloned(), steps.get(saved.current as usize).cloned()) else { continue };
            let with = |subframes| {
                let mut e = entry.clone();
                e.state.subframes = subframes;
                e
            };
            let after: Vec<Entry> = steps.iter().skip(saved.current as usize + 1).cloned().map(with).collect();
            let before: Vec<Entry> = steps.into_iter().take(saved.current as usize).map(with).collect();
            if tab.entries.len() + before.len() + after.len() > tab.max_entries {
                continue;
            }
            if at < current {
                current += before.len() + after.len();
            } else if at == current {
                current += before.len();
            }
            tab.entries[at].state.subframes = mine;
            tab.entries.splice(at + 1..at + 1, after);
            tab.entries.splice(at..at, before);
        }
        tab.index = Some(current);
        // El desplazamiento que cambio despues de escribir el historial.
        if let Some(s) = self.scrolls.iter().find(|s| same(s.window, s.tab, &s.url))
            && let Some(entry) = tab.entries.get_mut(current)
        {
            entry.state.scroll = (finite(s.at.0), finite(s.at.1));
        }
    }
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// La entrada guardada. Lo que no quepa en los topes de ahora se deja fuera.
fn entry_from(e: &SessionEntry, url: Url) -> Entry {
    // Uno que no se entiende ("null") es opaco: no comparte nada con nadie.
    let origin = e.origin.as_deref().map(|o| Url::parse(o).map_or_else(|_| Origin::new_opaque(), |u| u.origin()));
    let opaque = origin.as_ref().is_some_and(Origin::is_opaque);
    let name = |n: &String| if n.len() <= limits::MAX_HISTORY_KEY { n.clone() } else { String::new() };
    let state = |s: &Bytes| if !opaque && s.0.len() <= limits::MAX_HISTORY_STATE { s.0.clone() } else { Vec::new() };
    let state = crate::history::EntryState {
        key: name(&e.key),
        id: name(&e.id),
        origin,
        asked: e.asked.as_ref().map(|a| Arc::new(asked_from(a))),
        // No va a disco: un `about:blank` restaurado es de un origen opaco.
        inherited: None,
        state: state(&e.state),
        history_state: state(&e.history_state),
        scroll: (finite(e.scroll.0), finite(e.scroll.1)),
        skip: e.skip,
        // Las columnas de los marcos no se guardan.
        subframes: Default::default(),
        frame_skip: false,
        visited: e.visited,
        form: None,
        frames: Arc::default(),
        no_store: false,
        group: e.group,
        saved: None,
        sent: None,
        declined: false,
    };
    Entry { url, title: e.title.clone(), favicon: None, post: e.post, doc: None, state }
}

/// Las politicas de `Referer`, en el orden en que se guardan.
const POLICIES: [ReferrerPolicy; 8] = [
    ReferrerPolicy::NoReferrer,
    ReferrerPolicy::NoReferrerWhenDowngrade,
    ReferrerPolicy::SameOrigin,
    ReferrerPolicy::Origin,
    ReferrerPolicy::StrictOrigin,
    ReferrerPolicy::OriginWhenCrossOrigin,
    ReferrerPolicy::StrictOriginWhenCrossOrigin,
    ReferrerPolicy::UnsafeUrl,
];
const SPACES: [AddressSpace; 3] = [AddressSpace::Local, AddressSpace::Private, AddressSpace::Public];

pub(crate) fn asked_from(a: &SessionAsked) -> Asked {
    // Uno que no se entiende ("null") es opaco.
    let origin = |o: &String| Url::parse(o).ok().filter(|_| o.len() <= limits::MAX_URL).map_or_else(Origin::new_opaque, |u| u.origin());
    Asked {
        initiator: a.initiator.as_ref().map(origin),
        space: SPACES.get(usize::from(a.space)).copied().unwrap_or(AddressSpace::Public),
        referrer: a.referrer.as_deref().filter(|r| r.len() <= limits::MAX_URL).and_then(|r| Url::parse(r).ok()),
        policy: a.policy.and_then(|p| POLICIES.get(usize::from(p)).copied()),
        // No se guarda: al restaurar, un documento del disco lee lo de su carpeta.
        local: None,
    }
}

/// Lo que se guarda de quien pidio una entrada. De los sitios cuyo estado no se guarda no queda
/// rastro: ni como iniciador ni en el `Referer`.
pub(crate) fn asked_for_disk(a: &Asked, forgotten: impl Fn(&str) -> bool) -> SessionAsked {
    let gone = |u: &Url| u.host_str().is_some_and(&forgotten);
    let initiator = a.initiator.as_ref().map(|o| {
        let text = o.serialize();
        if Url::parse(&text).is_ok_and(|u| gone(&u)) { "null".into() } else { text }
    });
    SessionAsked {
        initiator,
        space: SPACES.iter().position(|s| *s == a.space).unwrap_or(2) as u8,
        referrer: a.referrer.as_ref().filter(|r| !gone(r)).map(|r| r.as_str().into()),
        policy: a.policy.and_then(|p| POLICIES.iter().position(|q| *q == p)).map(|i| i as u8),
    }
}

/// Las entradas de alrededor de la actual, cual es ella y donde esta cada una en la pestana.
/// `room`: lo que queda del tope; `forgotten`: los sitios cuyo estado no se guarda. `None` si no
/// cabe ni la actual.
fn back_of(tab: &Tab, room: &mut usize, forgotten: impl Fn(&str) -> bool) -> Option<(Vec<SessionEntry>, u32, Vec<usize>)> {
    let at = tab.index?;
    let (mut entries, mut current, mut places) = (Vec::new(), None, Vec::new());
    for k in tab.places_around(SAVED_AROUND) {
        let e = &tab.entries[k];
        let origin = e.state.origin.as_ref().map(Origin::serialize);
        let asked = e.state.asked.as_ref().map(|a| asked_for_disk(a, &forgotten));
        let asked_size = asked.as_ref().map_or(0, |a| a.initiator.as_ref().map_or(0, String::len) + a.referrer.as_ref().map_or(0, String::len));
        let base = e.url.as_str().len() + e.title.len() + asked_size;
        if base > *room {
            continue;
        }
        *room -= base;
        let opaque = e.state.origin.clone().unwrap_or_else(|| e.url.origin()).is_opaque();
        let size = e.state.state.len() + e.state.history_state.len();
        let keep = !opaque && !e.url.host_str().is_some_and(&forgotten) && size <= *room;
        let state = |s: &Vec<u8>| Bytes(if keep { s.clone() } else { Vec::new() });
        if keep {
            *room -= size;
        }
        if k == at {
            current = Some(entries.len() as u32);
        }
        places.push(k);
        entries.push(SessionEntry {
            url: e.url.as_str().into(),
            title: e.title.clone(),
            key: e.state.key.clone(),
            id: e.state.id.clone(),
            origin,
            asked,
            state: state(&e.state.state),
            history_state: state(&e.state.history_state),
            scroll: e.state.scroll,
            skip: e.state.skip,
            visited: e.state.visited,
            group: e.state.group,
            post: e.post,
        });
    }
    current.map(|c| (entries, c, places))
}

/// Lo escrito en las entradas que se guardan de cada pestana: la actual de cada una primero y,
/// si queda sitio, las demas. Nada de los sitios cuyos datos se borran al salir.
fn forms_of(stamps: &[BackStamp], tabs: &[&Tab], forgotten: impl Fn(&str) -> bool) -> Vec<SessionForm> {
    let mut room = MAX_SAVED_FORMS;
    let mut out = Vec::new();
    for around in 0..=SAVED_AROUND {
        for (stamp, tab) in stamps.iter().zip(tabs) {
            let (Some(at), Some(url)) = (tab.index, tab.url()) else { continue };
            let sides = [at.checked_sub(around), (around > 0).then(|| at + around)];
            for e in sides.into_iter().flatten().filter_map(|i| tab.entries.get(i)) {
                if e.state.no_store || e.url.host_str().is_some_and(&forgotten) {
                    continue;
                }
                let top = e.state.form.as_deref().filter(|f| f.url == e.url.as_str());
                let frames: Vec<_> = e.state.frames.iter().map(|f| (&f.path[..], &f.form)).collect();
                for (frame, form) in form_privacy::page_for_disk(top, &frames) {
                    let size = form.size();
                    let gone = !frame.is_empty() && Url::parse(&form.url).is_ok_and(|u| u.host_str().is_some_and(&forgotten));
                    if form.controls.is_empty() || size > room || gone {
                        continue;
                    }
                    room -= size;
                    let (window, tab, tab_url, key) = (stamp.window, stamp.tab, url.as_str().into(), e.state.key.clone());
                    out.push(SessionForm { window, tab, tab_url, key, frame, form });
                }
            }
        }
    }
    out
}

impl Tab {
    /// Su `sessionStorage`, para una pagina nueva. La primera de una ventana abierta por otra
    /// pagina lo estrena con una copia del de ella.
    pub(crate) fn storage_for_page(&mut self) -> Arc<LocalStorage> {
        if let Some(from) = self.opener_storage.take() {
            self.storage.copy_from(&from);
        }
        self.storage.clone()
    }
}

impl App {
    /// Lo guardado en disco: se lee solo para restaurar y no se queda en memoria.
    pub(crate) fn saved_tab_data(&self) -> SavedTabs {
        let profile = &self.s.profile;
        let forms = if profile.keep_form_text { profile.read_session_forms() } else { Vec::new() };
        let (history, frames) = profile.read_session_history();
        SavedTabs { storage: profile.read_session_storage(), history, frames, scrolls: profile.read_session_scroll(), forms }
    }

    /// Pone al dia lo que hay en disco de las pestanas.
    pub(crate) fn save_tab_data(&mut self) {
        self.save_tab_storage();
        self.save_tab_history();
    }

    /// Solo se codifica y se escribe lo que cambio: sin cambios, nada; si solo cambio el
    /// desplazamiento, un archivo pequeno con el de cada entrada actual.
    fn save_tab_history(&mut self) {
        let (mut stamps, mut scrolls, mut forms, mut tabs) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        if self.s.profile.settings.startup == profile::STARTUP_CONTINUE || self.s.keeper.restarting() {
            let cookies = self.s.normal.client.cookies();
            for (w, (_, kept)) in self.kept_tabs().into_iter().enumerate() {
                for (i, tab) in kept.into_iter().enumerate() {
                    let leaves = |u: &Url| u.host_str().is_some_and(|h| cookies.clears_on_exit(h));
                    let saved = tab.places_around(SAVED_AROUND).into_iter().enumerate();
                    let gone = saved.filter(|&(_, i)| leaves(&tab.entries[i].url) || tab.frames_of_sites(i, &leaves));
                    let forgotten = gone.fold(0, |m, (k, _)| m | 1 << k);
                    stamps.push(BackStamp { window: w as u32, tab: i as u32, id: tab.id, version: tab.entries.version(), index: tab.index, forgotten });
                    scrolls.push(tab.entries.scrolls());
                    forms.push(tab.entries.forms());
                    tabs.push(tab);
                }
            }
        }
        let cookies = self.s.normal.client.cookies();
        let forgotten = |h: &str| cookies.clears_on_exit(h);
        // Al arrancar no hay marcas: un archivo que ya no toca tener tambien se borra.
        let rebuild = stamps != self.written.back || (stamps.is_empty() && self.s.profile.has_session_back());
        // Lo escrito en formularios: su archivo aparte, que se rehace con el historial o cuando
        // cambia algo de lo escrito; sin «continuar» o con el ajuste apagado no hay.
        let keep = self.s.profile.keep_form_text && !stamps.is_empty();
        let typed = if keep && (rebuild || forms != self.written.forms) {
            Some(forms_of(&stamps, &tabs, forgotten))
        } else {
            (!keep && self.s.profile.has_session_forms()).then(Vec::new)
        };
        let back = rebuild.then(|| {
            let mut room = MAX_SAVED_HISTORY;
            let mut wanted = Vec::new();
            let back = stamps
                .iter()
                .zip(&tabs)
                .filter_map(|(stamp, tab)| {
                    let url: String = tab.url()?.as_str().into();
                    let (entries, current, places) = back_of(tab, &mut room, forgotten)?;
                    let (window, t) = (stamp.window, stamp.tab);
                    for (entry, at) in places.into_iter().enumerate() {
                        let saved = SessionFrames { window, tab: t, url: url.clone(), entry: entry as u32, steps: Vec::new(), current: 0 };
                        wanted.push(Wanted { tab, at, far: (entry as u32).abs_diff(current), saved });
                    }
                    Some(SessionBack { window, tab: t, url, entries, current })
                })
                .collect();
            (back, frames_for_disk(wanted, MAX_SAVED_FRAMES, &forgotten))
        });
        let moved: Option<Vec<SessionScroll>> = (!rebuild && scrolls != self.written.scrolls).then(|| {
            stamps
                .iter()
                .zip(&tabs)
                .filter_map(|(stamp, tab)| {
                    let entry = tab.entry()?;
                    Some(SessionScroll { window: stamp.window, tab: stamp.tab, url: entry.url.as_str().into(), at: entry.state.scroll })
                })
                .collect()
        });
        let pending = Pending { stamps, scrolls, forms, back, moved, typed };
        self.written.write_history(&mut self.s.profile, pending);
    }

    /// Tras borrar el historial desde `since`: lo de ese periodo tampoco queda en el atras y
    /// adelante de las pestanas abiertas, ni en las cerradas, ni en el disco.
    pub(crate) fn forget_tab_history(&mut self, since: i64) {
        // Una cerrada que se quedo en algo de ese periodo se va entera.
        self.s.closed.retain(|t| t.entry().is_some_and(|e| e.state.visited < since));
        for tab in self.tabs_of(false) {
            tab.forget_since(since);
            // Lo escrito no tiene fecha: se va todo.
            tab.drop_form_text();
        }
    }

    /// Tras quitar una direccion del historial: tampoco queda en el atras y adelante.
    pub(crate) fn forget_tab_url(&mut self, url: &str) {
        self.s.closed.retain(|t| t.url().is_some_and(|u| u.as_str() != url));
        for tab in self.tabs_of(false) {
            tab.forget_entries(|e| e.url.as_str() == url);
        }
    }

    /// Las pestanas de ese perfil: las abiertas y, del normal, las que se pueden reabrir.
    pub(crate) fn tabs_of(&mut self, incognito: bool) -> impl Iterator<Item = &mut Tab> {
        let closed = self.s.closed.iter_mut().filter(move |_| !incognito);
        self.windows.iter_mut().filter(move |w| w.incognito == incognito).flat_map(|w| &mut w.tabs).chain(closed)
    }

    /// Tras borrar los datos de `host`: ni su `sessionStorage` ni el estado de sus entradas.
    pub(crate) fn forget_tab_data(&mut self, incognito: bool, host: &str) {
        for tab in self.tabs_of(incognito) {
            tab.storage.clear_host(host);
            for e in tab.entries.iter_mut().filter(|e| e.url.host_str() == Some(host)) {
                (e.state.state, e.state.history_state, e.state.form) = (Vec::new(), Vec::new(), None);
            }
            // Lo de los marcos se va con el sitio entero, este en la entrada que este.
            let site = sillar_net::ClearFilter::site(host);
            let of_site = |u: &Url| u.host_str().is_some_and(|h| site.site_matches(h));
            for e in &mut tab.entries {
                e.state.subframes.forget_sites(&of_site);
            }
            let framed = |e: &Entry| !e.state.frames.is_empty() && e.url.host_str().is_some_and(|h| site.site_matches(h));
            if tab.entries.iter().any(framed) {
                tab.entries.iter_mut().filter(|e| framed(e)).for_each(|e| e.state.frames = Arc::default());
            }
        }
    }

    /// «Borrar los datos de este archivo»: lo que guardo el documento del disco de `page` y lo de
    /// sus marcos, y nada de los demas.
    pub(crate) fn clear_file_data(&mut self, incognito: bool, page: Option<sillar_protocol::PageId>, url: &Url) {
        let Some(file) = page.and_then(|p| self.s.procs.file_store_of(p)) else { return };
        self.s.ctx(incognito).storage.clear_file(&file);
        for tab in self.tabs_of(incognito) {
            tab.storage.clear_file(&file);
            for e in tab.entries.iter_mut().filter(|e| e.url.scheme() == "file" && e.url.path() == url.path()) {
                (e.state.state, e.state.history_state, e.state.form) = (Vec::new(), Vec::new(), None);
                e.state.frames = Arc::default();
            }
        }
        // Las paginas congeladas y las cerradas que aun escriben tienen copias.
        self.evict_all_bfcache();
        self.s.procs.forget_retired(incognito);
        let of = |partition: &str, origin: &str| partition == file || origin == file;
        self.s.procs.idb.clear(incognito, |p, o, _| of(p, o));
        let f = file.clone();
        self.s.procs.cache.clear(incognito, move |p, o, _| p == f || o == f);
        let f = file.clone();
        self.s.procs.opfs.clear(incognito, move |p, o, _| p == f || o == f);
        self.s.procs.clear_service_workers(incognito, of);
    }

    /// Tras borrar los datos de todos los sitios.
    pub(crate) fn clear_tab_data(&mut self, incognito: bool) {
        for tab in self.tabs_of(incognito) {
            tab.storage.clear();
            for e in &mut tab.entries {
                (e.state.state, e.state.history_state, e.state.form) = (Vec::new(), Vec::new(), None);
                e.state.frames = Arc::default();
                e.state.subframes = Default::default();
            }
        }
    }

    /// Las ventanas normales en el orden en que se guardan y, de cada una, las pestanas que
    /// vuelven: las que tienen direccion.
    pub(crate) fn kept_tabs(&self) -> Vec<(&BrowserWindow, Vec<&Tab>)> {
        let mut normal: Vec<&BrowserWindow> = self.windows.iter().filter(|w| !w.incognito).collect();
        // La usada por ultima vez, al final: al restaurar queda encima y recibe lo que se abra.
        normal.sort_by_key(|w| w.focus_seq);
        // Sin pestanas (se cerro la ultima) la ventana no vuelve.
        let kept = normal.into_iter().map(|w| (w, w.tabs.iter().filter(|t| t.url().is_some()).collect::<Vec<_>>()));
        kept.filter(|w| !w.1.is_empty()).collect()
    }

    fn save_tab_storage(&mut self) {
        let mut stamps = Vec::new();
        let mut stores = Vec::new();
        if self.s.profile.settings.startup == profile::STARTUP_CONTINUE || self.s.keeper.restarting() {
            let cookies = self.s.normal.client.cookies();
            let stays = |origin: &str| Url::parse(origin).ok().and_then(|u| u.host_str().map(|h| !cookies.clears_on_exit(h))) == Some(true);
            for (w, (_, tabs)) in self.kept_tabs().into_iter().enumerate() {
                for (i, tab) in tabs.into_iter().enumerate() {
                    let mut origins = tab.storage.origins();
                    origins.retain(|o| stays(o));
                    let Some(url) = tab.url().filter(|_| !origins.is_empty()) else { continue };
                    stamps.push(Stamp { window: w as u32, tab: i as u32, id: tab.id, url: url.as_str().into(), version: tab.storage.version(), origins });
                    stores.push(tab.storage.clone());
                }
            }
        }
        // Al arrancar no hay marcas: un archivo que ya no toca tener tambien se borra.
        if stamps == self.written.storage && !(stamps.is_empty() && self.s.profile.has_session_storage()) {
            return;
        }
        let mut room = MAX_SAVED;
        let areas = stamps.iter().zip(&stores).filter_map(|(stamp, store)| {
            let mut items = Vec::new();
            let mut left = MAX_SAVED_TAB.min(room);
            for origin in &stamp.origins {
                let area = store.area("", origin);
                let size: usize = area.iter().map(|(k, v)| origin.len() + k.len() + v.len()).sum();
                if size <= left && items.len() + area.len() <= sillar_protocol::wire::MAX_LIST {
                    left -= size;
                    room -= size;
                    items.extend(area.into_iter().map(|item| (origin.clone(), item)));
                }
            }
            (!items.is_empty()).then(|| SessionArea { window: stamp.window, tab: stamp.tab, url: stamp.url.clone(), items })
        });
        let areas: Vec<SessionArea> = areas.collect();
        self.written.write_storage(&mut self.s.profile, stamps, &areas);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(url: &str, visited: i64) -> SessionEntry {
        SessionEntry {
            url: url.into(),
            title: String::new(),
            key: String::new(),
            id: String::new(),
            origin: None,
            asked: None,
            state: Bytes(Vec::new()),
            history_state: Bytes(Vec::new()),
            scroll: (0.0, 0.0),
            skip: false,
            visited,
            group: 0,
            post: false,
        }
    }

    #[test]
    fn who_asked_for_an_entry_is_saved_without_the_sites_that_are_forgotten() {
        let url = |u: &str| Url::parse(u).unwrap();
        let asked = Asked {
            initiator: Some(url("https://otro.test/").origin()),
            space: AddressSpace::Private,
            referrer: Some(url("https://otro.test/p")),
            policy: Some(ReferrerPolicy::UnsafeUrl),
            local: None,
        };
        let back = asked_from(&asked_for_disk(&asked, |_| false));
        assert_eq!((back.initiator, back.space, back.referrer, back.policy), (asked.initiator.clone(), asked.space, asked.referrer.clone(), asked.policy));
        let gone = asked_for_disk(&asked, |h| h == "otro.test");
        assert_eq!((gone.initiator.as_deref(), gone.referrer), (Some("null"), None));
        // Uno opaco no se guarda como direccion, y vuelve opaco.
        let opaque = asked_for_disk(&Asked::unknown(), |_| false);
        assert_eq!(opaque.initiator.as_deref(), Some("null"));
        assert!(asked_from(&opaque).initiator.is_some_and(|o| o.is_opaque()));
        // De una sesion sin historial guardado no se sabe quien pidio la pagina.
        let data = SavedTabs { storage: Vec::new(), history: Vec::new(), frames: Vec::new(), scrolls: Vec::new(), forms: Vec::new() };
        let session = SessionTab { url: "https://a.test/".into(), title: String::new(), pinned: false };
        let mut tab = Tab::new(1);
        data.restore(&mut tab, 0, 0, &session, &url(&session.url));
        assert!(tab.entry().and_then(|e| e.state.asked.as_ref()?.initiator.as_ref()).is_some_and(Origin::is_opaque));
    }

    #[test]
    fn deleting_a_period_of_history_keeps_the_older_entries_of_a_restored_tab() {
        let mut entries = vec![saved("data:text/plain,vieja", 100), saved("https://a.test/reciente", 200), saved("https://a.test/actual", 300)];
        entries[1].skip = true;
        let back = SessionBack { window: 0, tab: 0, url: "https://a.test/actual".into(), entries, current: 2 };
        let data = SavedTabs { storage: Vec::new(), history: vec![back], frames: Vec::new(), scrolls: Vec::new(), forms: Vec::new() };
        let session = SessionTab { url: "https://a.test/actual".into(), title: String::new(), pinned: false };
        let mut tab = Tab::new(1);
        data.restore(&mut tab, 0, 0, &session, &Url::parse(&session.url).unwrap());
        let urls = |t: &Tab| t.entries.iter().map(|e| e.url.as_str().to_string()).collect::<Vec<_>>();
        assert_eq!(tab.entries.iter().map(|e| e.state.visited).collect::<Vec<_>>(), [100, 200, 300]);
        assert_eq!(tab.interface_target(-1), Some(0), "lo que se saltaba se sigue saltando");
        tab.forget_since(150);
        assert_eq!(urls(&tab), ["data:text/plain,vieja", "https://a.test/actual"]);
        assert_eq!(tab.index, Some(1));
        // Una nueva queda con la hora de ahora, y borrarlo todo no quita la actual.
        let entry =
            Entry { url: Url::parse("https://a.test/nueva").unwrap(), title: String::new(), favicon: None, post: false, doc: None, state: Default::default() };
        tab.commit_entry(entry, Transition::Typed, false);
        assert!(tab.entry().is_some_and(|e| e.state.visited > 300));
        tab.forget_since(i64::MIN);
        assert_eq!(urls(&tab), ["https://a.test/nueva"]);
    }

    #[test]
    fn a_write_that_fails_is_tried_again() {
        let dir = std::env::temp_dir().join(format!("sillar-sesion-reintento-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut profile = Profile::open(&dir);
        // Una carpeta donde va un archivo impide escribirlo.
        let files = ["sesion-historial.bin", "sesion-desplazamiento.bin", "sesion-formularios.bin", "sesion-almacen.bin"].map(|f| dir.join(f));
        let block = |on: bool| {
            for f in &files {
                if on { std::fs::create_dir_all(f).unwrap() } else { std::fs::remove_dir(f).unwrap() }
            }
        };
        let mark = || BackStamp { window: 0, tab: 0, id: 1, version: 1, index: Some(0), forgotten: 0 };
        let stamp = || Stamp { window: 0, tab: 0, id: 1, url: "https://a.test/".into(), version: 1, origins: Vec::new() };
        let entries = || SessionBack { window: 0, tab: 0, url: "https://a.test/".into(), entries: vec![saved("https://a.test/", 100)], current: 0 };
        let area = [SessionArea { window: 0, tab: 0, url: "https://a.test/".into(), items: vec![("https://a.test".into(), ("k".into(), "v".into()))] }];
        let typed = || {
            let form = sillar_protocol::FormState { url: "https://a.test/".into(), controls: Vec::new() };
            SessionForm { window: 0, tab: 0, tab_url: "https://a.test/".into(), key: "k".into(), frame: Vec::new(), form }
        };
        let whole = || Pending {
            stamps: vec![mark()],
            scrolls: vec![1],
            forms: vec![1],
            back: Some((vec![entries()], Vec::new())),
            moved: None,
            typed: Some(vec![typed()]),
        };
        let scroll = || {
            let at = SessionScroll { window: 0, tab: 0, url: "https://a.test/".into(), at: (0.0, 9.0) };
            Pending { stamps: vec![mark()], scrolls: vec![2], forms: vec![1], back: None, moved: Some(vec![at]), typed: None }
        };
        let mut written = Written::default();
        block(true);
        written.write_history(&mut profile, whole());
        written.write_storage(&mut profile, vec![stamp()], &area);
        assert!(written.back.is_empty() && written.scrolls.is_empty() && written.forms.is_empty() && written.storage.is_empty());
        block(false);
        written.write_history(&mut profile, whole());
        written.write_storage(&mut profile, vec![stamp()], &area);
        // Donde el sistema no sella no se escribe nada, tampoco en claro: todo sigue pendiente.
        if !sillar_crypto::seal::available() {
            assert!(written.back.is_empty() && written.scrolls.is_empty() && written.forms.is_empty() && written.storage.is_empty());
            assert!(files.iter().all(|f| !f.exists()));
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        }
        assert!(written.back == [mark()] && written.scrolls == [1] && written.forms == [1] && written.storage == [stamp()]);
        assert!(files[0].is_file() && files[2].is_file() && files[3].is_file());
        // Solo el desplazamiento.
        std::fs::create_dir_all(&files[1]).unwrap();
        written.write_history(&mut profile, scroll());
        assert_eq!(written.scrolls, [1]);
        std::fs::remove_dir(&files[1]).unwrap();
        written.write_history(&mut profile, scroll());
        assert_eq!(written.scrolls, [2]);
        assert_eq!(profile.read_session_scroll().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_later_scroll_wins_and_scrolling_is_not_a_change_of_the_entries() {
        let back = SessionBack { window: 0, tab: 0, url: "https://a.test/".into(), entries: vec![saved("https://a.test/", 100)], current: 0 };
        let later = SessionScroll { window: 0, tab: 0, url: "https://a.test/".into(), at: (0.0, 50.0) };
        let data = SavedTabs { storage: Vec::new(), history: vec![back], frames: Vec::new(), scrolls: vec![later], forms: Vec::new() };
        let session = SessionTab { url: "https://a.test/".into(), title: String::new(), pinned: false };
        let mut tab = Tab::new(1);
        data.restore(&mut tab, 0, 0, &session, &Url::parse(&session.url).unwrap());
        assert_eq!(tab.entry().map(|e| e.state.scroll), Some((0.0, 50.0)));
        tab.entries[0].doc = Some((1, 1));
        let was = (tab.entries.version(), tab.entries.scrolls());
        // Ni el mismo desplazamiento ni un gesto sin entradas que devolver cambian nada.
        tab.note_scroll(1, (0.0, 50.0));
        tab.user_activates();
        assert_eq!((tab.entries.version(), tab.entries.scrolls()), was);
        tab.note_scroll(1, (0.0, 80.0));
        assert_eq!((tab.entries.version(), tab.entries.scrolls()), (was.0, was.1 + 1));
    }
}
