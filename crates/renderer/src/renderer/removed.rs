//! Las paginas cuyo marco salio del documento que lo contenia (`FrameRemoved`) y que aun no se
//! han despedido. Lo apunta el hilo que lee del navegador en cuanto llega: el script que estaba
//! esperando una respuesta (un dialogo, las cookies, un XHR sincrono, un archivo) sigue ya sin
//! contexto de navegacion, antes de que el motor atienda su `ClosePage`.

use sillar_protocol::PageId;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

static REMOVED: Mutex<Vec<PageId>> = Mutex::new(Vec::new());
/// Cuantas hay: sin ninguna, la pregunta (que hacen `parent` o `innerWidth`) no mira nada mas.
static COUNT: AtomicUsize = AtomicUsize::new(0);

fn pages() -> MutexGuard<'static, Vec<PageId>> {
    REMOVED.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn mark(page: PageId) {
    let mut all = pages();
    all.push(page);
    COUNT.store(all.len(), Ordering::Release);
}

/// La pagina se despide: sus oyentes de salida corren con la ventana que tenian.
pub(super) fn forget(page: PageId) {
    let mut all = pages();
    all.retain(|&p| p != page);
    COUNT.store(all.len(), Ordering::Release);
}

pub(super) fn is(page: PageId) -> bool {
    COUNT.load(Ordering::Acquire) != 0 && pages().contains(&page)
}
