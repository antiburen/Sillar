//! El numero con que se senala lo guardado.

use std::sync::atomic::{AtomicU64, Ordering};

/// Senala una entrada guardada (credencial o direccion) mientras viva el proceso: no se reutiliza
/// ni se guarda en disco. Lo pintado y lo elegido llevan este numero y nunca un puesto en una
/// lista: con la entrada ya quitada no se hace nada, y nunca se hace sobre otra.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EntryId(u64);

impl EntryId {
    pub(super) fn new() -> EntryId {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        EntryId(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
