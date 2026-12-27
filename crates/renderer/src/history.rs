//! Lo que pasa entre una pagina y el historial de su pestana: las entradas que ve, y el
//! desplazamiento y lo escrito en los formularios que el navegador recuerda de ellas.

use crate::renderer::engine::EngineHost;
use sillar_engine::{Page, SavedControl};
use std::time::{Duration, Instant};

/// Cuanto se junta lo escrito antes de contarlo (el segundo de Chrome).
const FORM_SYNC: Duration = Duration::from_secs(1);

/// La posicion de la actual entre las entradas de su documento.
pub(crate) fn document_index(v: &sillar_protocol::HistoryView) -> u32 {
    let at = (v.current as usize).min(v.entries.len());
    v.entries[..at].iter().rev().take_while(|e| e.same_document).count() as u32
}

/// Una entrada del historial como la espera la API de la pagina.
pub(crate) fn entry(e: sillar_protocol::HistoryItem) -> sillar_webapi::HistoryEntry {
    sillar_webapi::HistoryEntry { key: e.key, id: e.id, url: e.url, same_document: e.same_document, state: e.state.0 }
}

/// Las entradas del historial como las espera la API de la pagina.
pub(crate) fn list(v: sillar_protocol::HistoryView) -> sillar_webapi::HistoryList {
    sillar_webapi::HistoryList {
        entries: v.entries.into_iter().map(entry).collect(),
        current: v.current,
        position: v.position,
        length: v.length,
        history_state: v.history_state.0,
        from: v.from.map(entry),
        kind: v.kind.min(u32::from(sillar_webapi::SYNC)) as u8,
    }
}

/// El desplazamiento que ya sabe el navegador.
#[derive(Default)]
pub(crate) struct Scroll((f32, f32));

impl Scroll {
    /// Documento nuevo: si vuelve a una entrada del historial, a donde se dejo.
    pub(crate) fn load(&mut self, page: &mut Page, to: Option<(f32, f32)>) {
        self.0 = (0.0, 0.0);
        page.restore_scroll(to);
    }

    /// Cuenta al navegador donde esta el documento, si ha cambiado.
    pub(crate) fn report(&mut self, page: &mut Page, host: &mut dyn EngineHost) {
        if let Some(at) = page.saved_scroll()
            && at != self.0
        {
            self.0 = at;
            host.scroll_position(at.0, at.1);
        }
    }
}

/// Los formularios del documento: lo que el navegador ya sabe de ellos y cuando volver a
/// contarlo.
#[derive(Default)]
pub(crate) struct Forms {
    seen: u64,
    due: Option<Instant>,
    sent: sillar_protocol::FormState,
}

impl Forms {
    /// Documento nuevo: si vuelve a una entrada del historial, con lo que se dejo escrito.
    pub(crate) fn load(&mut self, page: &mut Page, form: sillar_protocol::FormState) {
        *self = Forms { sent: form.clone(), ..Forms::default() };
        let control =
            |c: sillar_protocol::SavedControl| SavedControl { form: c.form, name: c.name, kind: c.kind, nth: c.nth, values: c.values, card_code: c.card_code };
        page.restore_forms(form.url, form.controls.into_iter().map(control).collect());
    }

    /// Cuenta al navegador lo escrito si ha cambiado: al rato de empezar a cambiar o, con `now`
    /// (se navega, se sale o se esconde la pagina), ya. Devuelve cuando hay que volver.
    pub(crate) fn report(&mut self, page: &Page, host: &mut dyn EngineHost, leaving: bool) {
        let revision = page.forms_revision();
        if revision != self.seen {
            self.seen = revision;
            self.due.get_or_insert_with(|| Instant::now() + FORM_SYNC);
        }
        if self.due.is_some_and(|at| leaving || at <= Instant::now()) {
            self.due = None;
            if let Some((url, controls)) = page.save_forms() {
                let control = |c: SavedControl| sillar_protocol::SavedControl {
                    form: c.form,
                    name: c.name,
                    kind: c.kind,
                    nth: c.nth,
                    values: c.values,
                    card_code: c.card_code,
                };
                let state = sillar_protocol::FormState { url, controls: controls.into_iter().map(control).collect() };
                // Sin nada escrito antes ni ahora, no hay que contarlo.
                if state != self.sent && !(state.controls.is_empty() && self.sent.controls.is_empty()) {
                    host.form_state(&state);
                    self.sent = state;
                }
            }
        }
    }

    /// Cuando hay que volver a llamar a [`Forms::report`].
    pub(crate) fn due(&self) -> Option<Instant> {
        self.due
    }
}
