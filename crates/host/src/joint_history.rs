//! El historial conjunto, visto desde quien lleva los marcos. Lo que un marco cambia dentro de su
//! documento sale hacia la interfaz con el nombre del marco, que pone el host (un renderer solo
//! puede hablar del suyo), y cada documento de la pestana se entera de cuantas entradas hay.

use crate::host::{PageEvent, Processes};
use rsm_protocol::{DocumentId, HistoryItem, HistoryView, PageId, ToRenderer};
use rsm_url::Url;

/// `HistoryList::kind` de un aviso que solo trae la longitud y la posicion.
const LENGTH_ONLY: u32 = 4;

/// El documento de un marco.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FrameDoc {
    pub page: PageId,
    pub doc: DocumentId,
}

/// La entrada que un marco deja, como la sabe el host si es la primera que deja.
#[derive(Clone, Debug, Default)]
pub struct FrameLeft {
    pub key: String,
    pub id: String,
    pub url: String,
}

/// Un cambio de entrada dentro del documento de un marco (ver `PageEvent::SameDocument`).
#[derive(Clone, Debug)]
pub struct FrameChange {
    pub url: String,
    pub replace: bool,
    pub key: String,
    pub id: String,
    pub state: Vec<u8>,
    pub history_state: Vec<u8>,
    pub left: FrameLeft,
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
    if rsm_sys::crypto::random_bytes(&mut b).is_err() {
        return String::new();
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: Vec<String> = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", h[0..4].concat(), h[4..6].concat(), h[6..8].concat(), h[8..10].concat(), h[10..16].concat())
}

impl Processes {
    /// El documento del marco sigue en su pagina.
    pub fn frame_alive(&self, frame: FrameDoc) -> bool {
        self.pages.get(&frame.page).is_some_and(|p| p.doc == frame.doc && p.tree.link.is_some())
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

    /// El documento de un marco empieza con su entrada y con las cuentas de la pestana.
    pub(crate) fn frame_history(&mut self, page: PageId, context: &mut ToRenderer) {
        let top = self.top_of(page);
        let Some((position, length)) = self.pages.get(&top).map(|p| p.tree.joint.tab) else { return };
        let (position, length) = (position.min(length.saturating_sub(1)), length.clamp(1, 50));
        let Some(p) = self.pages.get_mut(&page) else { return };
        let first = (new_entry_id(), new_entry_id());
        p.tree.joint.first = first.clone();
        let ToRenderer::ScriptContext { history, history_length, .. } = context else { return };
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
        (new_key, new_id): (String, String),
        (state, history_state): (Vec<u8>, Vec<u8>),
        out: &mut Vec<PageEvent>,
    ) {
        let top = self.top_of(page);
        let Some(p) = self.pages.get(&page).filter(|_| top != page) else { return };
        let (key, id) = p.tree.joint.first.clone();
        let left = FrameLeft { key, id, url: from.as_str().into() };
        let frame = FrameDoc { page, doc: p.doc };
        let change = FrameChange { url: to.as_str().into(), replace, key: new_key, id: new_id, state, history_state, left };
        out.push(PageEvent::FrameEntry { page: top, frame, change: Box::new(change) });
    }

    /// `navigation.traverseTo`, `back` y `forward` en el marco `page`.
    pub(crate) fn frame_history_traverse(&mut self, page: PageId, key: String, out: &mut Vec<PageEvent>) {
        let top = self.top_of(page);
        if let Some(p) = self.pages.get(&page).filter(|_| top != page) {
            out.push(PageEvent::FrameTraverse { page: top, frame: FrameDoc { page, doc: p.doc }, key });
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
