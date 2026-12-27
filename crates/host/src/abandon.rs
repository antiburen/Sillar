//! Antes de dejar atras un documento, que puede estar en un script que no acaba: se le dice a su
//! renderer, y al de sus marcos, que lo corte si no termina en un plazo (`ToRenderer::Abandon`).
//! Aqui esta la politica; el renderer solo obedece, y uno que no lo haga no gana nada: sigue el
//! aviso de pagina colgada y el tope de siempre de sus scripts.
//!
//! Solo se manda cuando ya esta decidido que se va, por quien usa el navegador o porque se cierra.
//! De lo que navega la propia pagina no se dice nada: puede estar guardando despues de pedirlo.

use crate::host::Processes;
use sillar_protocol::{PageId, ToRenderer, limits};

/// Quien usa el navegador cierra la pestana o la ventana, o el documento quita el marco.
pub const CLOSED_MS: u32 = 1000;
/// Quien usa el navegador se va a otra parte, o la pagina se cierra a si misma y puede estar
/// acabando lo que hacia.
pub const LEFT_MS: u32 = 5000;

impl Processes {
    /// El documento de `page` y los de sus marcos se van: lo que corra en ellos, en `after_ms`.
    /// Si se dice dos veces, el renderer se queda con la primera.
    pub fn abandon(&mut self, page: PageId, after_ms: u32) {
        let inside = |mut p: PageId| {
            for _ in 0..=limits::MAX_FRAME_DEPTH {
                if p == page {
                    return true;
                }
                let Some((_, f)) = self.frame_of(p) else { break };
                p = f.parent;
            }
            false
        };
        let pages: Vec<PageId> = std::iter::once(page).chain(self.frames.values().filter_map(|f| f.page).filter(|&p| inside(p))).collect();
        for p in pages {
            self.send_page(p, ToRenderer::Abandon { page: p, after_ms });
        }
    }
}
