//! Lo que se le dice al documento que se deja por otro (`pageswap`) y al que vuelve de la cache
//! de ida y vuelta (`pagereveal` y `navigation.activation`).

use super::App;

impl App {
    /// `pageswap` del documento de la pestana, antes de que la respuesta `head` lo sustituya (ver
    /// [`Tab::swap`](crate::history::Tab::swap)).
    pub(super) fn swap_to(&mut self, w: usize, t: usize, head: &rsm_net::ResponseHead) -> (String, String) {
        let tab = &self.windows[w].tabs[t];
        let (Some(page), Some(nav)) = (tab.page, tab.nav.as_ref()) else { return Default::default() };
        let inherited = nav.inherited.as_ref().map(|i| i.origin().clone());
        tab.swap(&mut self.s.procs, page, head, nav.transition, nav.replace, inherited)
    }

    /// La pestana deja su documento por una pagina que no es de su origen (una del navegador o
    /// una de error): `pageswap` sin `activation`.
    pub(super) fn swap_away(&mut self, w: usize, t: usize) {
        if let Some(page) = self.windows[w].tabs[t].page {
            self.s.procs.swap(page, 0, None);
        }
    }

    /// Antes de volver a la entrada `j`, cuyo documento `page` esta en la cache: `pageswap` en el
    /// que se deja y la nueva `navigation.activation` en el que vuelve.
    pub(super) fn swap_back(&mut self, w: usize, t: usize, j: usize, page: rsm_protocol::PageId) {
        let tab = &self.windows[w].tabs[t];
        let Some((entry, from)) = tab.activation_items(j) else { return };
        if let Some(shown) = tab.page {
            let told = from.is_some() && self.s.procs.same_opener_policy(shown, page);
            let to = told.then(|| Box::new(entry.clone()));
            self.s.procs.swap(shown, 3, to);
        }
        self.s.procs.reveal(page, entry, from);
    }
}
