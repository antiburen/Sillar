//! Lo que un documento que se va puede mandar todavia (HTML: el mensaje se encola en el destino al
//! mandarlo, aunque quien lo manda se descargue despues). El navegador compromete el documento nuevo
//! antes de que el renderer corra `pageswap`, `pagehide` y `unload` del viejo, asi que lo que estos
//! mandan llega cuando ya no esta.
//!
//! Al retirarlo se apunta, con lo que se sabia de el, a quien puede escribir: a su padre, a su
//! ventana de nivel superior y a su `opener` (cada uno con el documento que tenian), a sus puertos y
//! a sus canales. El renderer solo nombra algo de esa lista, desde el mismo proceso y con el mismo
//! numero de documento, dentro del plazo de [`super::storage_access::Retired`] y de los topes de
//! aqui: no lee nada, no abre puertos ni ventanas, no transfiere puertos y no navega.

use crate::coord::Key;
use crate::frames::Route;
use crate::host::Processes;
use sillar_protocol::{BroadcastOp, DocumentId, PageId, ToBrowser, WindowRef, limits};
use sillar_url::Url;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Mensajes que se admiten de un documento retirado, y sus datos en total.
pub(crate) const MESSAGES: usize = 256;
pub(crate) const BYTES: usize = 4 << 20;

struct Addressee {
    /// Como lo nombra el que se va; `member`, tambien por su pagina (compartian agente).
    name: WindowRef,
    member: bool,
    to: PageId,
    doc: DocumentId,
    /// Como ve el destino a quien se lo manda.
    source: WindowRef,
}

#[derive(Default)]
pub(crate) struct Agenda {
    windows: Vec<Addressee>,
    /// Puerto del que se va -> (pagina, documento, puerto) al otro lado.
    ports: HashMap<u64, (PageId, DocumentId, u64)>,
    key: Option<Key>,
    /// (contexto, canal) -> nombre.
    channels: HashMap<(u32, u32), String>,
    messages: usize,
    /// Compartido con lo anunciado, cuyos datos llegan despues.
    bytes: Arc<AtomicUsize>,
}

impl Agenda {
    /// Lo que queda de `bytes` para `len` mas: se descuenta si cabe.
    pub(crate) fn pay(bytes: &AtomicUsize, len: usize) -> bool {
        bytes.try_update(Ordering::Relaxed, Ordering::Relaxed, |left| left.checked_sub(len)).is_ok()
    }
}

/// Lo que pide un mensaje, ya cotejado con la agenda.
enum Wanted {
    Window(PageId, DocumentId, WindowRef, String),
    Port(PageId, DocumentId, u64),
    Channel(Key, String),
}

impl Processes {
    /// La agenda del documento de `page`, antes de que olvide sus puertos y sus canales.
    pub(crate) fn agenda(&mut self, page: PageId) -> Agenda {
        let Some((host, doc)) = self.pages.get(&page).map(|p| (p.host, p.doc)) else { return Agenda::default() };
        let mut windows = Vec::new();
        for name in [WindowRef::Parent {}, WindowRef::Top {}, WindowRef::Opener {}] {
            let Some(to) = self.resolve(page, &name).filter(|&to| to != page) else { continue };
            let Some(doc) = self.page_doc(to) else { continue };
            let (member, source) = (self.same_agent(page, to), self.source_of(page, to));
            windows.push(Addressee { name, member, to, doc, source });
        }
        let ports = self.ports.outgoing(page).into_iter().filter_map(|(port, (to, theirs))| Some((port, (to, self.page_doc(to)?, theirs)))).collect();
        let channels = self.coord.channels(host, page, doc).into_iter().collect();
        Agenda { windows, ports, key: self.coord_key(page), channels, messages: MESSAGES, bytes: Arc::new(AtomicUsize::new(BYTES)) }
    }

    /// La politica del documento nuevo (COOP) pudo sacar la ventana de su grupo: el que se va ya no
    /// tiene `opener`.
    pub(crate) fn agenda_regroup(&mut self, page: PageId) {
        let Some(mut retired) = self.pages.get_mut(&page).and_then(|p| p.retired.take()) else { return };
        retired.agenda.windows.retain(|a| a.name != WindowRef::Opener {} || self.same_group(page, a.to));
        if let Some(p) = self.pages.get_mut(&page) {
            p.retired = Some(retired);
        }
    }

    /// A donde va `m`, del documento retirado `doc` de `page` en el renderer `host`. Fuera de su
    /// agenda, de plazo o de topes, o si el destino ya es otro documento, a ningun sitio.
    pub(crate) fn farewell(&mut self, host: u32, page: PageId, doc: DocumentId, m: &ToBrowser) -> Route {
        let retired = match self.pages.get_mut(&page) {
            Some(p) => p.retired.as_mut(),
            None => self.closed.get(host, page).map(|c| c.1),
        };
        let Some((origin, agenda)) = retired.and_then(|r| r.agenda_of(host, doc)) else { return Route::Nowhere };
        let origin = origin.serialize();
        let wanted = match m {
            // Los canales que abra al irse, para mandar por ellos.
            ToBrowser::Broadcast { ctx, op: BroadcastOp::Open { channel, name }, .. } => {
                if agenda.channels.len() < limits::MAX_CLIENT_CHANNELS {
                    agenda.channels.insert((*ctx, *channel), name.clone());
                }
                None
            }
            ToBrowser::Broadcast { ctx, op: BroadcastOp::Close { channel }, .. } => {
                agenda.channels.remove(&(*ctx, *channel));
                None
            }
            ToBrowser::Broadcast { ctx, op: BroadcastOp::Post { channel, .. }, .. } => {
                agenda.key.clone().zip(agenda.channels.get(&(*ctx, *channel)).cloned()).map(|(key, name)| Wanted::Channel(key, name))
            }
            // Con puertos que transferir no sale: sin ellos seria otro mensaje.
            ToBrowser::PostMessage { target, target_origin, ports, .. } if ports.is_empty() => agenda
                .windows
                .iter()
                .find(|a| a.name == *target || a.member && *target == WindowRef::Member { page: a.to })
                .map(|a| Wanted::Window(a.to, a.doc, a.source.clone(), target_origin.clone())),
            ToBrowser::PortMessage { port, ports, .. } if ports.is_empty() => agenda.ports.get(port).map(|&(to, doc, port)| Wanted::Port(to, doc, port)),
            _ => None,
        };
        let Some(wanted) = wanted.filter(|_| agenda.messages > 0) else { return Route::Nowhere };
        agenda.messages -= 1;
        let bytes = agenda.bytes.clone();
        // El destino tiene que seguir siendo el documento que se apunto.
        let current = |to: PageId, doc: DocumentId| self.pages.get(&to).filter(|p| p.doc == doc);
        let route = match wanted {
            Wanted::Window(to, doc, source, target_origin) => {
                let Some(dest) = current(to, doc).and_then(|p| p.ctx.as_ref()) else { return Route::Nowhere };
                let allowed = target_origin == "*" || Url::parse(&target_origin).is_ok_and(|u| !u.origin().is_opaque() && u.origin().same_origin(&dest.origin));
                if !allowed {
                    return Route::Nowhere;
                }
                Route::Frame { to, doc, source, origin, ports: Vec::new() }
            }
            Wanted::Port(to, doc, port) if current(to, doc).is_some() => Route::Port { to, doc, port, ports: Vec::new() },
            Wanted::Port(..) => return Route::Nowhere,
            Wanted::Channel(key, name) => Route::Broadcast { targets: self.coord.listeners(&key, &name, None) },
        };
        Route::Late { bytes, route: Box::new(route) }
    }
}
