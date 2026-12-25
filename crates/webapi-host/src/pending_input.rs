//! Entrada del usuario que el renderer ya tiene y aun no ha atendido
//! (`navigator.scheduling.isInputPending`). La cuenta, por pagina, el hilo que lee del navegador
//! al llegar y el principal al atenderla. Un guion solo sabe de la de los documentos a los que
//! llega, los que dice [`enter`]: ante la duda, no hay ninguna.

use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

struct Waiting {
    page: u32,
    doc: u64,
    /// Discreta (teclas, botones, texto) y continua (movimientos y rueda).
    count: [u32; 2],
}

static WAITING: Mutex<Vec<Waiting>> = Mutex::new(Vec::new());
/// Cuantas paginas tienen algo: sin ninguna, la pregunta (que hay webs que la hacen miles de
/// veces por tarea) no mira nada mas.
static PAGES: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// (pagina, documento) de los que ve el guion que va a correr en este hilo.
    static VISIBLE: RefCell<Vec<(u32, u64)>> = const { RefCell::new(Vec::new()) };
}

fn waiting() -> MutexGuard<'static, Vec<Waiting>> {
    WAITING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Llega entrada para el documento `doc` de `page`.
pub fn arrived(page: u32, doc: u64, continuous: bool) {
    let mut all = waiting();
    let at = all.iter().position(|w| w.page == page && w.doc == doc).unwrap_or_else(|| {
        all.push(Waiting { page, doc, count: [0, 0] });
        all.len() - 1
    });
    all[at].count[usize::from(continuous)] += 1;
    PAGES.store(all.len(), Ordering::Release);
}

/// Se atiende una de las de `page`.
pub fn handled(page: u32, continuous: bool) {
    let c = usize::from(continuous);
    let mut all = waiting();
    if let Some(w) = all.iter_mut().find(|w| w.page == page && w.count[c] > 0) {
        w.count[c] -= 1;
    }
    all.retain(|w| w.count != [0, 0]);
    PAGES.store(all.len(), Ordering::Release);
}

/// La pagina se va.
pub fn forget(page: u32) {
    let mut all = waiting();
    all.retain(|w| w.page != page);
    PAGES.store(all.len(), Ordering::Release);
}

/// No queda nada en la cola: la cuenta no puede irse arrastrando.
pub fn clear() {
    waiting().clear();
    PAGES.store(0, Ordering::Release);
}

/// El guion que va a correr en este hilo llega a estos documentos (los de su agente), hasta
/// [`leave`].
pub fn enter(documents: impl IntoIterator<Item = (u32, u64)>) {
    VISIBLE.with_borrow_mut(|v| {
        v.clear();
        v.extend(documents);
    });
}

pub fn leave() {
    VISIBLE.with_borrow_mut(Vec::clear);
}

pub fn pending(include_continuous: bool) -> bool {
    if PAGES.load(Ordering::Acquire) == 0 {
        return false;
    }
    VISIBLE.with_borrow(|visible| waiting().iter().any(|w| (w.count[0] > 0 || include_continuous && w.count[1] > 0) && visible.contains(&(w.page, w.doc))))
}
