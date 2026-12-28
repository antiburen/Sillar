//! El historial conjunto, visto desde quien lleva los marcos. Lo que un marco cambia, dentro de su
//! documento o cargando otro, sale hacia la interfaz con el nombre del marco, que pone el host (un
//! renderer solo puede hablar del suyo), y cada documento de la pestana se entera de cuantas
//! entradas hay. Quien puede recorrerlas y que vuelve a cargar cada marco se decide tambien aqui.

use crate::frames::{Source, before_unload::FrameLoad};
use crate::host::{PageEvent, Processes};
use sillar_net::{AddressSpace, Request};
use sillar_protocol::{DocumentId, FrameId, HistoryItem, HistoryView, PageId, ToRenderer, sandbox};
use sillar_url::{Origin, Url};
use std::sync::Arc;

/// `HistoryList::kind` de un aviso que solo trae la longitud y la posicion.
const LENGTH_ONLY: u32 = 4;

/// Lo mas que se guarda de un documento que no vuelve a pedirse a la red (`srcdoc`, `blob:`).
const MAX_WRITTEN: usize = 256 << 10;

/// Como se vuelve a poner en un marco un documento que tuvo.
#[derive(Clone, Debug, Default)]
pub enum FrameSource {
    /// `about:blank`: el documento en blanco del marco.
    #[default]
    Blank,
    /// Se pide otra vez su direccion, con GET y como se pidio.
    Url(Arc<Asked>),
    /// `srcdoc` y `blob:`: lo que habia escrito entonces, que guarda el navegador.
    Written(Arc<str>),
    /// Un `about:blank` que pidio el propio marco: lo que heredo, que guarda el navegador.
    Inherited(Arc<crate::Inherited>),
    /// Llego de un POST, o es demasiado grande para guardarlo: no se vuelve a poner.
    Gone,
}

/// Lo de la peticion con la que llego un documento de la red (de arriba o de un marco). Volver a
/// su entrada la repite con ello, no con lo de quien lo contiene ni lo de quien recorre: con otro
/// iniciador cambiarian `Sec-Fetch-Site`, las cookies `SameSite`, el `Referer` y lo que puede
/// alcanzar de la red local. Como en Chrome, de las redirecciones no queda mas que la direccion
/// final.
#[derive(Debug)]
pub struct Asked {
    /// `None`: el navegador (lo que escribe el usuario, un marcador).
    pub initiator: Option<Origin>,
    pub space: AddressSpace,
    pub referrer: Option<Url>,
    pub policy: Option<sillar_net::ReferrerPolicy>,
    /// La carpeta por la que un documento del disco pidio el archivo; `None`: lo abrio el usuario
    /// (o no es del disco). El permiso no se guarda: [`Processes::repeat`] lo calcula cada vez.
    pub local: Option<Arc<sillar_net::LocalFolder>>,
}

impl Asked {
    pub fn of(r: &Request) -> Asked {
        Asked {
            initiator: r.initiator.clone(),
            space: r.initiator_address_space,
            referrer: r.referrer.clone(),
            policy: r.referrer_policy,
            local: r.local.as_ref().map(|read| read.folder.clone()),
        }
    }

    /// Todo lo de la peticion menos el archivo (ver [`Processes::repeat`]).
    pub(crate) fn repeat(&self, r: &mut Request) {
        (r.initiator, r.initiator_address_space) = (self.initiator.clone(), self.space);
        (r.referrer, r.referrer_policy) = (self.referrer.clone(), self.policy);
    }

    /// Con lo que de verdad se mando como `Referer` al ultimo salto.
    pub fn sent(self, referrer: Option<&str>) -> Asked {
        Asked { referrer: referrer.and_then(|r| Url::parse(r).ok()), ..self }
    }

    /// La entrada que anade el propio documento (`pushState`, un fragmento): suya y desde su red
    /// (`space`), con el `Referer` con el que llego, como en Chrome.
    pub fn by(&self, document: Origin, space: AddressSpace) -> Asked {
        Asked { initiator: Some(document), space, referrer: self.referrer.clone(), policy: self.policy, local: self.local.clone() }
    }

    /// Lo que no se sabe quien pidio (guardado por una version anterior): como si fuera otro
    /// sitio, sin cookies `Strict`. La red local no se le niega: lo que el usuario tenia abierto de
    /// su equipo o de su red dejaria de cargar.
    pub fn unknown() -> Asked {
        Asked { initiator: Some(Origin::new_opaque()), space: AddressSpace::Local, referrer: None, policy: None, local: None }
    }

    /// Lo que ocupa lo guardado.
    pub fn size(&self) -> usize {
        self.referrer.as_ref().map_or(0, |r| r.as_str().len())
    }
}

/// Lo que muestra un marco, como lo sabe el host.
#[derive(Clone, Debug, Default)]
pub struct FrameShown {
    /// Su documento; 0 el documento en blanco, que no tiene pagina.
    pub doc: DocumentId,
    pub url: String,
    pub origin: String,
    pub source: FrameSource,
    /// Clave e identificador de la entrada.
    pub key: String,
    pub id: String,
    /// Llego con `no-store`: sus estados no van a disco.
    pub no_store: bool,
    /// Cuando empezo a mostrarlo (segundos Unix): borrar el historial de un periodo mira esto.
    pub visited: i64,
}

/// La hora de ahora, en segundos Unix.
fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Un marco deja `left` y ahora muestra `new`: otra entrada de su documento o un documento nuevo.
#[derive(Clone, Debug)]
pub struct FrameChange {
    pub left: FrameShown,
    pub new: FrameShown,
    pub replace: bool,
    /// `new` es `left` cargado otra vez por un recorrido: el historial no cambia, solo de documento.
    pub restored: bool,
    /// Donde esta el marco, para volver a ponerlo en otro documento de arriba.
    pub place: Option<Arc<crate::frame_entries::Place>>,
    pub state: Vec<u8>,
    pub history_state: Vec<u8>,
}

/// Como entra en el historial lo que un marco esta cargando.
#[derive(Default)]
pub(crate) enum Entering {
    #[default]
    Replace,
    Add,
    /// Lo pide un recorrido: lo que habia en la entrada y la lista con la que empieza su documento.
    Restore(Box<(FrameShown, HistoryView)>),
}

/// Lo que la pestana y sus documentos saben del historial conjunto.
#[derive(Default)]
pub(crate) struct Joint {
    /// En la pagina: posicion de la entrada actual y `history.length`.
    tab: (u32, u32),
    /// En la pagina: un cambio de lo anterior aun sin contar a sus documentos.
    unsent: Unsent,
    /// En un marco: clave e identificador de la entrada con la que cargo su documento.
    first: (String, String),
}

/// Los cambios de una vuelta del bucle se cuentan una vez, con el ultimo valor: un renderer que
/// alterna atras y adelante no hace escribir a todos los documentos por cada mensaje suyo. Guarda
/// a cual no hace falta contarselo.
#[derive(Default)]
struct Unsent(Option<Option<PageId>>);

impl Unsent {
    fn note(&mut self, except: Option<PageId>) {
        self.0 = Some(match self.0 {
            // Otro cambio con otra excepcion: a alguno de los dos le falta, se manda a todos.
            Some(before) if before != except => None,
            _ => except,
        });
    }
}

/// Un identificador de entrada del historial (UUID v4).
pub fn new_entry_id() -> String {
    let mut b = [0u8; 16];
    // Sin azar del sistema no se inventa: la entrada queda sin nombre.
    if sillar_crypto::fachada::random(&mut b).is_err() {
        return String::new();
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: Vec<String> = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", h[0..4].concat(), h[4..6].concat(), h[6..8].concat(), h[8..10].concat(), h[10..16].concat())
}

impl Processes {
    /// El documento del marco: `None` si el marco ya no esta, `Some(None)` en su documento en
    /// blanco.
    pub fn frame_showing(&self, frame: FrameId) -> Option<Option<(PageId, DocumentId)>> {
        let f = self.frames.get(&frame)?;
        Some(f.page.and_then(|p| Some((p, self.pages.get(&p)?.doc))))
    }

    /// Si el documento de `requester` puede pedir un recorrido que cambia `frames` (y la pagina de
    /// arriba, con `top_changes`). Uno aislado sin `allow-top-navigation` solo mueve lo suyo y lo
    /// que contiene.
    pub fn may_traverse(&self, requester: PageId, top_changes: bool, frames: &[FrameId]) -> bool {
        let Some(p) = self.pages.get(&requester) else { return false };
        let Some(own) = self.frame_id(requester) else { return true };
        let flags = self.frame_sandbox(requester);
        let gesture = p.last_input.is_some_and(|t| t.elapsed() < self.cfg.user_activation);
        if flags & sandbox::ON == 0 || sandbox::allows(flags, sandbox::TOP_NAVIGATION) || (flags & sandbox::TOP_NAVIGATION_BY_USER != 0 && gesture) {
            return true;
        }
        !top_changes && frames.iter().all(|f| *f == own || self.frames.get(f).is_some_and(|f| self.page_within(f.parent, requester)))
    }

    /// Vuelve a poner en el marco lo que tenia en una entrada, como otra navegacion suya (con su
    /// `sandbox` y la `frame-src` de ahora). `view`: la lista con la que empieza el documento.
    pub fn frame_load_entry(&mut self, frame: FrameId, target: &FrameShown, view: HistoryView) {
        let Some((parent, sandbox)) = self.frames.get(&frame).map(|f| (f.parent, f.sandbox)) else { return };
        let Ok(url) = Url::parse(&target.url) else { return };
        self.expect_load(frame);
        let source = match &target.source {
            FrameSource::Blank => Source::Blank,
            FrameSource::Inherited(inherited) => Source::Inherited { url, inherited: inherited.clone() },
            // Lo demas de su peticion lo pone la carga (ver `Processes::asked_before`).
            FrameSource::Url(_) => Source::Net { url, method: "GET".into(), body: None, content_type: None, check: None, referrer_policy: None },
            FrameSource::Written(text) if url.scheme() == "blob" => Source::Blob { url, text: text.to_string() },
            FrameSource::Written(text) => Source::Srcdoc(text.to_string()),
            // Nunca se reenvia: el marco se queda sin nada que mostrar, y la consola dice por que.
            FrameSource::Gone => return self.block_frame(frame, &target.url, "no se vuelve a enviar lo que lo trajo"),
        };
        let entering = Entering::Restore(Box::new((target.clone(), view)));
        if let Some(f) = self.frames.get_mut(&frame) {
            f.restoring = true;
        }
        if let Some(l) = self.hold_frame_load(FrameLoad { id: frame, source, initiator: parent, gesture: false, sandbox, entering }) {
            self.load_frame_now(l);
        }
    }

    /// La peticion con la que el documento de `page` se pide a si mismo (`location.reload()`).
    pub fn own_request(&self, page: PageId) -> Option<Asked> {
        let ctx = self.pages.get(&page)?.ctx.as_ref()?;
        // El `Referer` no sale de su origen, aunque el documento no quiera mandarlo a nadie mas.
        let policy = Some(sillar_net::ReferrerPolicy::SameOrigin);
        Some(Asked {
            initiator: Some(ctx.origin.clone()),
            space: ctx.address_space,
            referrer: self.referrer_source(page),
            policy,
            local: ctx.local.as_ref().and_then(crate::LocalDoc::asked_folder),
        })
    }

    /// Lo de la peticion original del documento que un recorrido vuelve a pedir en el marco.
    pub(crate) fn asked_before(&self, frame: FrameId) -> Option<Arc<Asked>> {
        match &self.frames.get(&frame)?.entering {
            Entering::Restore(to) => match &to.0.source {
                FrameSource::Url(asked) => Some(asked.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Un recorrido deja el marco en lo que ya muestra: lo que estuviera cargando se abandona.
    pub fn frame_stay(&mut self, frame: FrameId) {
        if let Some(f) = self.frames.get_mut(&frame) {
            f.restoring = false;
        }
        self.keep_frame(frame);
    }

    /// Como entra en el historial la navegacion que empieza en el marco: el primer documento y lo
    /// que sustituye (tambien antes de acabar de cargar, sin gesto, y la misma direccion) no anaden.
    pub(crate) fn frame_entering(&self, frame: FrameId, url: &str, replace: bool, gesture: bool) -> Entering {
        let Some(f) = self.frames.get(&frame) else { return Entering::Replace };
        let shown = f.shown.as_ref().map(|s| f.page.and_then(|p| self.pages.get(&p)?.ctx.as_ref()).map_or(s.url.as_str(), |c| c.url.as_str()));
        match shown {
            Some(now) if !replace && now != url && (f.settled || gesture) => Entering::Add,
            _ => Entering::Replace,
        }
    }

    /// El marco ya muestra un documento nuevo (`page`; sin ella, el documento en blanco): la
    /// interfaz se entera de lo que cambia en el historial.
    pub(crate) fn frame_entered(&mut self, frame: FrameId, page: Option<PageId>, source: FrameSource) {
        let Some(f) = self.frames.get_mut(&frame) else { return };
        let (entering, top, parent) = (std::mem::take(&mut f.entering), f.top, f.parent);
        let shown = |p: &Self| {
            let n = p.pages.get(&page?)?;
            let (ctx, (key, id)) = (n.ctx.as_ref()?, n.tree.joint.first.clone());
            let no_store = n.tree.forms.no_store;
            Some(FrameShown { doc: n.doc, url: ctx.url.as_str().into(), origin: ctx.origin.serialize(), source, key, id, no_store, visited: now() })
        };
        let new = match shown(self) {
            Some(new) => new,
            // El documento en blanco con el que nace un marco no es nada que recorrer.
            None if page.is_some() || self.frames.get(&frame).is_none_or(|f| f.shown.is_none()) => return,
            None => {
                let origin = self.pages.get(&parent).and_then(|p| p.ctx.as_ref()).map_or_else(String::new, |c| c.origin.serialize());
                let (key, id) = match &entering {
                    Entering::Restore(to) => (to.0.key.clone(), to.0.id.clone()),
                    _ => (new_entry_id(), new_entry_id()),
                };
                FrameShown { doc: 0, url: "about:blank".into(), origin, source: FrameSource::Blank, key, id, no_store: false, visited: now() }
            }
        };
        let Some(f) = self.frames.get_mut(&frame) else { return };
        let before = f.shown.replace(Box::new(new.clone()));
        let (left, replace, restored) = match entering {
            Entering::Restore(to) => (to.0, true, true),
            entering => match before {
                Some(left) => (*left, matches!(entering, Entering::Replace), false),
                None => return,
            },
        };
        let place = self.frame_spot(frame).map(|p| p.1);
        self.frame_changed(top, frame, FrameChange { left, new, replace, restored, place, state: Vec::new(), history_state: Vec::new() });
    }

    /// Lo que se guarda para volver a escribir un documento que no viene de la red.
    pub(crate) fn written_source(text: &str) -> FrameSource {
        if text.len() <= MAX_WRITTEN { FrameSource::Written(text.into()) } else { FrameSource::Gone }
    }

    fn frame_changed(&mut self, page: PageId, frame: FrameId, change: FrameChange) {
        self.deferred.push(PageEvent::FrameEntry { page, frame, change: Box::new(change) });
        self.inbox.wake();
    }

    /// El historial de la pestana `top` tiene `length` entradas y esta en la `position`: lo saben
    /// sus documentos, menos el de `except`, que es quien lo cambio y lleva ya la cuenta. Sale con
    /// [`Processes::flush_joint_history`].
    pub fn joint_history(&mut self, top: PageId, position: u32, length: u32, except: Option<PageId>) {
        let Some(p) = self.pages.get_mut(&top) else { return };
        if std::mem::replace(&mut p.tree.joint.tab, (position, length)) != (position, length) {
            p.tree.joint.unsent.note(except);
        }
    }

    /// Cuenta a los documentos los cambios pendientes de [`Processes::joint_history`]. Lo hacen
    /// [`Processes::poll`] y la aplicacion al acabar cada suceso.
    pub fn flush_joint_history(&mut self) {
        let due: Vec<(PageId, (u32, u32), Option<PageId>)> =
            self.pages.iter_mut().filter_map(|(id, p)| p.tree.joint.unsent.0.take().map(|except| (*id, p.tree.joint.tab, except))).collect();
        for (top, (position, length), except) in due {
            let pages: Vec<(PageId, DocumentId)> =
                self.pages.iter().filter(|(id, _)| Some(**id) != except && self.top_of(**id) == top).map(|(id, p)| (*id, p.doc)).collect();
            for (page, doc) in pages {
                let history = Box::new(HistoryView { position, length, kind: LENGTH_ONLY, ..Default::default() });
                self.send_page(page, ToRenderer::HistoryList { page, doc, history });
            }
        }
    }

    /// El documento de un marco empieza con su entrada y con las cuentas de la pestana; si lo trae
    /// un recorrido, con las que tenia.
    pub(crate) fn frame_history(&mut self, page: PageId, context: &mut ToRenderer) {
        let top = self.top_of(page);
        let Some((position, length)) = self.pages.get(&top).map(|p| p.tree.joint.tab) else { return };
        let adds = self.frame_of(page).is_some_and(|(_, f)| matches!(f.entering, Entering::Add));
        // Sustituye a lo que el marco ensenaba (el primer documento de un marco no cuenta).
        let replaces = self.frame_of(page).is_some_and(|(_, f)| matches!(f.entering, Entering::Replace) && f.shown.is_some());
        let (mut position, mut length) = (position.min(length.saturating_sub(1)), length.clamp(1, 50));
        // La entrada que este documento anade aun no la conto la interfaz: sus scripts ya la ven.
        if adds {
            (position, length) = (position + 1, (position + 2).min(50));
        }
        let Some(p) = self.pages.get_mut(&page) else { return };
        let to = match p.tree.link.and_then(|f| self.frames.get(&f)).map(|f| &f.entering) {
            Some(Entering::Restore(to)) => Some(&**to),
            _ => None,
        };
        // Lo que habia en la entrada solo lo recibe un documento del mismo origen que aquel: tras
        // una redireccion (o aislado, sin origen) no se entera de nada de ello.
        let origin = p.ctx.as_ref().filter(|c| !c.origin.is_opaque()).map(|c| c.origin.serialize());
        let restore = to.filter(|to| origin.as_ref() == Some(&to.0.origin));
        let first = restore.map_or_else(|| (new_entry_id(), new_entry_id()), |to| (to.0.key.clone(), to.0.id.clone()));
        p.tree.joint.first = first.clone();
        let ToRenderer::ScriptContext { history, history_length, navigation_kind, .. } = context else { return };
        if to.is_some() {
            *navigation_kind = 2;
        }
        // `navigation.activation.navigationType`: 0 `push`, 1 `replace`, 2 `reload`, 3 `traverse`.
        history.kind = match *navigation_kind {
            2 => 3,
            1 => 2,
            _ => u32::from(replaces),
        };
        if let Some((_, view)) = restore {
            (history.entries, history.current, history.history_state) = (view.entries.clone(), view.current, view.history_state.clone());
            (history.position, history.length, *history_length) = (position, length, length);
            return;
        }
        let url = p.ctx.as_ref().filter(|c| !c.origin.is_opaque()).map(|c| c.url.as_str().to_string());
        let entry = url.map(|url| HistoryItem { key: first.0, id: first.1, url, same_document: true, state: Default::default() });
        // Solo lo de las entradas: lo escrito que se le devuelve va tambien en `history`.
        (history.entries, history.position, history.length) = (entry.into_iter().collect(), position, length);
        *history_length = length;
    }

    /// El marco `page` cambio de entrada dentro de su documento: estaba en `left`.
    pub(crate) fn frame_same_document(
        &mut self,
        page: PageId,
        (from, to): (&Url, Url),
        replace: bool,
        (key, id): (String, String),
        (state, history_state): (Vec<u8>, Vec<u8>),
        out: &mut Vec<PageEvent>,
    ) {
        let top = self.top_of(page);
        let Some(p) = self.pages.get(&page).filter(|_| top != page) else { return };
        let Some((frame, shown)) = p.tree.link.and_then(|id| Some((id, self.frames.get(&id)?.shown.as_ref()?))) else { return };
        let (first_key, first_id) = p.tree.joint.first.clone();
        let left = FrameShown { url: from.as_str().into(), key: first_key, id: first_id, ..(**shown).clone() };
        let new = FrameShown { url: to.as_str().into(), key, id, visited: now(), ..left.clone() };
        let place = self.frame_spot(frame).map(|p| p.1);
        let change = FrameChange { left, new, replace, restored: false, place, state, history_state };
        out.push(PageEvent::FrameEntry { page: top, frame, change: Box::new(change) });
    }

    /// `navigation.traverseTo`, `back` y `forward` en el marco `page`.
    pub(crate) fn frame_history_traverse(&mut self, page: PageId, key: String, out: &mut Vec<PageEvent>) {
        let top = self.top_of(page);
        if let Some(frame) = self.frame_id(page) {
            out.push(PageEvent::FrameTraverse { page: top, frame, key });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Unsent;

    #[test]
    fn the_changes_of_a_turn_are_told_once() {
        let mut unsent = Unsent::default();
        unsent.note(Some(3));
        unsent.note(Some(3));
        assert_eq!(unsent.0.take(), Some(Some(3)));
        unsent.note(Some(3));
        unsent.note(Some(4));
        unsent.note(Some(4));
        assert_eq!(unsent.0.take(), Some(None));
        unsent.note(None);
        unsent.note(Some(3));
        assert_eq!(unsent.0.take(), Some(None));
        assert_eq!(unsent.0, None);
    }
}
