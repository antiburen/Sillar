//! Lo que un worker tiene abierto (escritores y manejadores sincronos): se suelta cuando su hilo
//! acaba, sin esperar a que lo cierre el script. Lo de una ventana lo suelta el navegador al irse
//! el documento.

use rsm_webapi_host::fsaccess::FsCall;
use rsm_webapi_host::host::ThreadServices;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

/// Un hilo tiene un solo contexto de worker.
#[derive(Default)]
pub(crate) struct Open {
    services: RefCell<Option<Arc<dyn ThreadServices>>>,
    /// Numero de lo abierto y si es un manejador sincrono.
    handles: RefCell<HashMap<u64, bool>>,
}

thread_local! {
    static OPEN: RefCell<Weak<Open>> = const { RefCell::new(Weak::new()) };
    static NUMBER: Cell<u32> = const { Cell::new(0) };
}

impl Open {
    /// La del hilo, que vive lo que viva quien la guarde.
    pub(crate) fn new(services: Arc<dyn ThreadServices>) -> Rc<Open> {
        let open = Rc::new(Open { services: RefCell::new(Some(services)), handles: RefCell::default() });
        OPEN.with(|o| *o.borrow_mut() = Rc::downgrade(&open));
        open
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let Some(services) = self.services.get_mut().take() else { return };
        for (handle, access) in self.handles.get_mut().drain() {
            let call = if access { FsCall::AccessClose { handle } } else { FsCall::Discard { writer: handle } };
            // Sin esperar la respuesta.
            let _ = services.fs_call_now(call, &|| true);
        }
    }
}

fn with(f: impl FnOnce(&Open)) {
    OPEN.with(|o| {
        if let Some(open) = o.borrow().upgrade() {
            f(&open);
        }
    });
}

/// Se ha abierto `handle` (en una ventana no hace nada).
pub(crate) fn opened(handle: u64, access: bool) {
    with(|o| {
        o.handles.borrow_mut().insert(handle, access);
    });
}

/// Se ha pedido cerrar `handle`.
pub(crate) fn released(handle: u64) {
    with(|o| {
        o.handles.borrow_mut().remove(&handle);
    });
}

/// Los numeros de las peticiones de un worker, que no salen de el.
pub(crate) fn number() -> u32 {
    NUMBER.with(|n| {
        n.set(n.get().wrapping_add(1).max(1));
        n.get()
    })
}
