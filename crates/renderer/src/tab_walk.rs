//! El recorrido con Tab entre documentos: lo que este proceso contesta al navegador, que es quien
//! decide a cual va el foco.

use crate::renderer::engine::{EngineHost, PageEngine};
use sillar_protocol::{DocumentId, InputEvent, TabEntry, ToBrowser};

/// Entrega `event` al documento y, si era un Tab del usuario, da lo que hay que contestar.
pub(crate) fn input(e: &mut dyn PageEngine, host: &mut dyn EngineHost, doc: DocumentId, event: &InputEvent) -> Option<ToBrowser> {
    e.input(host, event);
    // La tecla que el navegador tambien usa: se le dice si la pagina la anulo.
    if let InputEvent::Key { ask: ask @ 1.., .. } = *event {
        return Some(ToBrowser::KeyAnswer { page: host.page(), ask, prevented: e.keydown_cancelled() });
    }
    event.walks_focus()?;
    let step = e.tab_walk(host, None);
    Some(ToBrowser::TabDone { page: host.page(), doc, step })
}

/// El navegador manda entrar en el documento: se contesta si solo preguntaba.
pub(crate) fn enter(e: &mut dyn PageEngine, host: &mut dyn EngineHost, doc: DocumentId, entry: TabEntry) -> Option<ToBrowser> {
    let step = e.tab_walk(host, Some(entry));
    (!entry.commit).then(|| ToBrowser::TabDone { page: host.page(), doc, step })
}
