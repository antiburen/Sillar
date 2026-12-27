//! Lo que se le dice al documento que se deja por otro (`pageswap`) y al que vuelve de la cache
//! de ida y vuelta (`pagereveal` y `navigation.activation`).

use super::{App, Transition};
use crate::host::SiteKey;

impl App {
    /// `pageswap` del documento de la pestana, antes de que la respuesta `head` lo sustituya por el
    /// documento del renderer `key` (ver [`Tab::swap`](crate::history::Tab::swap)). Devuelve la
    /// clave y el id de la entrada nueva y la ficha de la transicion entre los dos, si la admite.
    ///
    /// La admite (css-view-transitions-2, «can navigation trigger a cross-document
    /// view-transition?») la que no es una recarga y recorre el historial o la pidio la pagina y no
    /// la interfaz; los origenes y las redirecciones los mira la historia. Ademas los dos tienen
    /// que ir en el mismo proceso: las imagenes no salen de el.
    pub(super) fn swap_to(&mut self, w: usize, t: usize, head: &sillar_net::ResponseHead, key: &SiteKey) -> (String, String, u64) {
        let tab = &self.windows[w].tabs[t];
        let (Some(page), Some(nav)) = (tab.page, tab.nav.as_ref()) else { return Default::default() };
        let inherited = nav.inherited.as_ref().map(|i| i.origin().clone());
        let traversal = matches!(nav.transition, Transition::BackForward(_));
        let may = nav.transition != Transition::Reload && (traversal || nav.from_page) && self.s.procs.page_key(page) == Some(key);
        tab.swap(&mut self.s.procs, head, nav.transition, nav.replace, inherited, may)
    }

    /// La pestana deja su documento por una pagina que no es de su origen (una del navegador o
    /// una de error): `pageswap` sin `activation`.
    pub(super) fn swap_away(&mut self, w: usize, t: usize) {
        if let Some(page) = self.windows[w].tabs[t].page {
            self.s.procs.swap(page, 0, None, false);
        }
    }

    /// Antes de volver a la entrada `j`, cuyo documento `page` esta en la cache: `pageswap` en el
    /// que se deja y la nueva `navigation.activation` en el que vuelve.
    pub(super) fn swap_back(&mut self, w: usize, t: usize, j: usize, page: sillar_protocol::PageId) {
        let tab = &self.windows[w].tabs[t];
        let Some((entry, from)) = tab.activation_items(j) else { return };
        let mut token = 0;
        if let Some(shown) = tab.page {
            let told = from.is_some() && self.s.procs.same_opener_policy(shown, page);
            let to = told.then(|| Box::new(entry.clone()));
            // Un recorrido admite transicion aunque lo pida la interfaz.
            let may = from.is_some() && self.s.procs.same_process(shown, page);
            token = self.s.procs.swap(shown, 3, to, may);
        }
        self.s.procs.reveal(page, entry, from, token);
    }
}
