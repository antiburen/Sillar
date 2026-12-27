//! Volver a una entrada con un documento nuevo arriba: sus marcos recuperan lo que tenian (ver
//! `sillar_host::frame_entries`) y las entradas que anadieron siguen, como en Chrome.
//!
//! Los marcos del documento nuevo son otros: hasta que cada uno vuelve, su columna queda apartada
//! con un nombre que no es de ningun marco.

use super::Subframes;
use crate::app::tab::{Entry, Tab, Transition};
use sillar_host::FrameSource;
use sillar_host::frame_entries::{Place, SavedFrame};
use sillar_protocol::{DocumentId, FrameId};
use sillar_url::Url;

/// Marca de una columna apartada: el host numera los marcos desde 1 y no llega tan arriba.
const ASIDE: FrameId = 1 << 31;

/// La columna apartada numero `n`.
pub(super) fn aside(n: FrameId) -> FrameId {
    n | ASIDE
}

pub(super) fn is_aside(frame: FrameId) -> bool {
    frame & ASIDE != 0
}

impl Subframes {
    /// Se borraron datos de los sitios que cumplen `goes`: no queda nada de sus marcos, ni de los
    /// que estaban dentro de un documento suyo.
    pub(crate) fn forget_sites(&mut self, goes: &dyn Fn(&Url) -> bool) {
        self.0.retain(|(_, item)| !of_sites(item, goes));
    }

    /// Si algun marco es de un sitio que cumple `goes`.
    pub(crate) fn any_of_sites(&self, goes: &dyn Fn(&Url) -> bool) -> bool {
        self.0.iter().any(|(_, item)| of_sites(item, goes))
    }

    /// Aparta las columnas de los marcos que pueden volver; las demas se quitan.
    pub(in crate::history) fn set_aside(&mut self) {
        self.0.retain(|(_, item)| item.place.is_some() && matches!(item.source, FrameSource::Url(_)));
        self.0.iter_mut().for_each(|(frame, _)| *frame |= ASIDE);
    }
}

/// El marco es de uno de esos sitios, o esta dentro de un documento de uno.
fn of_sites(item: &super::FrameItem, goes: &dyn Fn(&Url) -> bool) -> bool {
    let gone = |url: &str| Url::parse(url).is_ok_and(|u| goes(&u));
    gone(&item.url) || gone(&item.origin) || item.place.as_ref().is_some_and(|p| gone(&p.parent))
}

impl Tab {
    /// La entrada cuyos marcos hay que devolver al documento que va a mostrar `url`: la que se
    /// recorre, o la actual si aun no estaba cargada (copiada, reabierta, descartada). Recargar a
    /// la vista carga lo declarado, como en Chrome.
    pub(crate) fn returns_to(&self, url: &Url, transition: Transition) -> Option<usize> {
        let at = match transition {
            Transition::BackForward(i) => i,
            Transition::Reload => self.index?,
            _ => return None,
        };
        let old = self.entries.get(at)?;
        let loaded = old.doc.is_some_and(|d| Some(d.0) == self.page);
        (old.url == *url && !(transition == Transition::Reload && loaded)).then_some(at)
    }

    /// Lo que se le da al documento que va a mostrar `e` para sus marcos.
    pub(crate) fn frames_to_restore(&self, e: &Entry, transition: Transition) -> Vec<SavedFrame> {
        let Some(at) = self.returns_to(&e.url, transition).filter(|&at| self.entries[at].state.group == e.state.group) else {
            return Vec::new();
        };
        let columns = &self.entries[at].state.subframes.0;
        columns
            .iter()
            .filter_map(|(frame, item)| {
                let place = item.place.clone().filter(|_| matches!(item.source, FrameSource::Url(_)))?;
                Some(SavedFrame { place, shown: item.shown(), view: self.frame_view(*frame, at)? })
            })
            .collect()
    }

    /// Antes de confirmar `e`, que vuelve a la entrada `at`: se lleva sus columnas, apartadas. Con
    /// otro grupo (otro origen) no son suyas.
    pub(crate) fn carry_frames(&self, e: &mut Entry, at: usize) {
        let Some(old) = self.entries.get(at).filter(|old| old.state.group == e.state.group) else { return };
        e.state.subframes = old.state.subframes.clone();
        e.state.subframes.set_aside();
        e.state.frame_skip = old.state.frame_skip;
    }

    /// El marco nuevo `frame`, que esta en `place`, vuelve a tener lo que era el documento `doc`:
    /// la columna apartada es suya.
    pub(super) fn frame_back(&mut self, frame: FrameId, place: &Place, doc: DocumentId) {
        let Some(at) = self.index.filter(|&i| i < self.entries.len()) else { return };
        if self.entries[at].state.subframes.get(frame).is_some() {
            return;
        }
        let mine = |item: &super::FrameItem| item.doc == doc && item.place.as_deref() == Some(place);
        let columns = self.entries.iter().flat_map(|e| &e.state.subframes.0);
        let Some(aside) = columns.into_iter().find(|(f, item)| f & ASIDE != 0 && mine(item)).map(|(f, _)| *f) else { return };
        for i in 0..self.entries.len() {
            self.entries[i].state.subframes.0.iter_mut().filter(|(f, _)| *f == aside).for_each(|(f, _)| *f = frame);
        }
    }
}
