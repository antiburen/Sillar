//! Las pestanas cerradas que se pueden reabrir: con su atras y adelante, sus marcos, el
//! desplazamiento, `history.state` y su `sessionStorage`, como en Chrome. Solo en memoria y solo
//! las de ventanas normales; borrar el historial o los datos las alcanza como a las abiertas.

use crate::app::App;
use crate::app::tab::{Entry, Internal, Tab, Transition};
use sillar_url::Url;
use std::sync::Arc;

/// Pestanas cerradas recordadas.
const MAX_CLOSED: usize = 25;
/// Lo que ocupan juntas como mucho (ver [`Tab::kept_bytes`]).
const MAX_CLOSED_BYTES: usize = 16 << 20;

impl App {
    /// Guarda de `tab`, que se cierra, lo que hace falta para reabrirla.
    pub(super) fn keep_closed(&mut self, tab: &Tab) {
        // Una pestana nueva sin mas historia no interesa.
        if tab.url().is_none_or(|u| tab.entries.len() == 1 && Internal::from_url(u) == Some(Internal::NewTab)) {
            return;
        }
        let mut kept = Tab::new(self.s.id());
        kept.duplicate_from(tab);
        // La respuesta de un formulario no se guarda: reabrirla ni la ensena ni la vuelve a pedir.
        for e in &mut kept.entries {
            (e.state.saved, e.state.sent) = (None, None);
        }
        self.push_closed(kept);
    }

    /// La pestana de una sesion que no se restaura: solo se sabe su direccion y su titulo.
    pub(crate) fn keep_address_closed(&mut self, url: Url, title: String) {
        let mut kept = Tab::new(self.s.id());
        let mut entry = Entry { url, title, favicon: None, post: false, doc: None, state: Default::default() };
        entry.state.asked = Some(Arc::new(sillar_host::Asked::unknown()));
        kept.commit_entry(entry, Transition::Generated, false);
        self.push_closed(kept);
    }

    fn push_closed(&mut self, mut tab: Tab) {
        if !self.s.profile.keep_form_text {
            tab.drop_form_text();
        }
        self.s.closed.push(tab);
        trim(&mut self.s.closed, MAX_CLOSED, MAX_CLOSED_BYTES);
    }

    /// Reabre la ultima cerrada al final de la ventana `w`, como quien la duplica. En incognito,
    /// nada: como Chrome, ni se guardan las suyas ni se traen las de fuera.
    pub(super) fn reopen_closed(&mut self, w: usize) {
        if self.windows[w].incognito {
            return;
        }
        let Some(mut closed) = self.s.closed.pop() else { return };
        // El ajuste puede haber cambiado desde que se cerro.
        if !self.s.profile.keep_form_text {
            closed.drop_form_text();
        }
        let n = self.windows[w].tabs.len();
        let t = self.new_tab(w, n, true);
        self.windows[w].tabs[t].duplicate_from(&closed);
        self.load_copy(w, t);
    }
}

/// Fuera las mas antiguas hasta caber; si la que queda sola no cabe, se queda sin su
/// `sessionStorage`.
fn trim(closed: &mut Vec<Tab>, max: usize, max_bytes: usize) {
    let mut total: usize = closed.iter().map(Tab::kept_bytes).sum();
    while closed.len() > 1 && (closed.len() > max || total > max_bytes) {
        total -= closed.remove(0).kept_bytes();
    }
    if total > max_bytes
        && let Some(last) = closed.last()
    {
        last.storage.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_protocol::StorageOp;

    fn tab(id: u64, stored: usize) -> Tab {
        let mut t = Tab::new(id);
        let url = Url::parse("https://a.example/").unwrap();
        t.commit_entry(Entry { url, title: String::new(), favicon: None, post: false, doc: None, state: Default::default() }, Transition::Typed, false);
        t.storage.apply("https://a.example", "https://a.example", &StorageOp::Set { key: "k".into(), value: "v".repeat(stored) });
        t
    }

    #[test]
    fn the_oldest_closed_tabs_go_when_there_are_too_many_or_do_not_fit() {
        let ids = |v: &[Tab]| v.iter().map(|t| t.id).collect::<Vec<_>>();
        let mut closed: Vec<Tab> = (1..=4).map(|i| tab(i, 1000)).collect();
        let one = closed[0].kept_bytes();
        assert!(one > 1000);
        trim(&mut closed, 3, 100 * one);
        assert_eq!(ids(&closed), [2, 3, 4]);
        trim(&mut closed, 3, 2 * one);
        assert_eq!(ids(&closed), [3, 4]);
        // Una sola que no cabe se queda, sin lo que mas ocupa.
        trim(&mut closed, 3, one / 2);
        assert_eq!(ids(&closed), [4]);
        assert_eq!(closed[0].storage.bytes(), 0);
    }
}
