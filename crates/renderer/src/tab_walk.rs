//! El recorrido con Tab entre documentos: lo que este proceso contesta al navegador, que es quien
//! decide a cual va el foco.

use crate::renderer::engine::{EngineHost, PageEngine};
use rsm_protocol::{DocumentId, InputEvent, TabEntry, ToBrowser};

/// Entrega `event` al documento y, si era un Tab del usuario, da lo que hay que contestar.
pub(crate) fn input(e: &mut dyn PageEngine, host: &mut dyn EngineHost, doc: DocumentId, event: &InputEvent) -> Option<ToBrowser> {
    e.input(host, event);
    event.walks_focus()?;
    let step = e.tab_walk(host, None);
    Some(ToBrowser::TabDone { page: host.page(), doc, step })
}

/// El navegador manda entrar en el documento: se contesta si solo preguntaba.
pub(crate) fn enter(e: &mut dyn PageEngine, host: &mut dyn EngineHost, doc: DocumentId, entry: TabEntry) -> Option<ToBrowser> {
    let step = e.tab_walk(host, Some(entry));
    (!entry.commit).then(|| ToBrowser::TabDone { page: host.page(), doc, step })
}
