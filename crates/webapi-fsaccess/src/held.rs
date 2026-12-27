//! Lo que un worker tiene abierto (escritores y manejadores sincronos): se suelta cuando su hilo
//! acaba, sin esperar a que lo cierre el script. Lo de una ventana lo suelta el navegador al irse
//! el documento.

use crate::cache::File;
use sillar_webapi_host::fsaccess::FsCall;
use sillar_webapi_host::host::ThreadServices;
use std::cell::{Cell, RefCell, RefMut};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

/// El modo `readwrite-unsafe` de `AccessOpen`.
const UNSAFE: u8 = 2;

/// Un hilo tiene un solo contexto de worker.
#[derive(Default)]
pub(crate) struct Open {
    services: RefCell<Option<Arc<dyn ThreadServices>>>,
    /// Numero de lo abierto y si es un manejador sincrono.
    handles: RefCell<HashMap<u64, bool>>,
    /// El modo de los manejadores pedidos, por numero de peticion, hasta que llegan.
    asked: RefCell<HashMap<u64, u8>>,
    /// De los manejadores cuyo archivo no puede cambiar otro: lo que se sabe de el.
    files: RefCell<HashMap<u64, File>>,
}

thread_local! {
    static OPEN: RefCell<Weak<Open>> = const { RefCell::new(Weak::new()) };
    static NUMBER: Cell<u32> = const { Cell::new(0) };
}

impl Open {
    /// La del hilo, que vive lo que viva quien la guarde.
    pub(crate) fn new(services: Arc<dyn ThreadServices>) -> Rc<Open> {
        let open = Rc::new(Open::default());
        *open.services.borrow_mut() = Some(services);
        OPEN.with(|o| *o.borrow_mut() = Rc::downgrade(&open));
        open
    }
}

impl Open {
    /// Lo que se sabe del archivo de `handle`; sin ello, cada operacion va al navegador.
    pub(crate) fn file(&self, handle: u64) -> Option<RefMut<'_, File>> {
        RefMut::filter_map(self.files.borrow_mut(), |files| files.get_mut(&handle)).ok()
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

/// Se ha pedido un manejador sincrono en modo `mode` con la peticion `request`.
pub(crate) fn asked(request: u64, mode: u8) {
    with(|o| {
        o.asked.borrow_mut().insert(request, mode);
    });
}

/// Llego la respuesta de `request`: el modo que pedia, si pedia un manejador sincrono.
pub(crate) fn answered(request: u64) -> Option<u8> {
    OPEN.with(|o| o.borrow().upgrade())?.asked.borrow_mut().remove(&request)
}

/// Llego el manejador `handle`, de un archivo de `size` bytes. En `readwrite` y `read-only` nadie
/// mas lo puede cambiar, y el renderer lleva su tamano.
pub(crate) fn access(mode: Option<u8>, handle: u64, size: u64) {
    with(|o| {
        if mode.is_some_and(|mode| mode != UNSAFE) {
            o.files.borrow_mut().insert(handle, File::new(handle, size));
        }
    });
}

/// Se ha pedido cerrar `handle`.
pub(crate) fn released(handle: u64) {
    with(|o| {
        o.handles.borrow_mut().remove(&handle);
        o.files.borrow_mut().remove(&handle);
    });
}

/// Los numeros de las peticiones de un worker, que no salen de el.
pub(crate) fn number() -> u32 {
    NUMBER.with(|n| {
        n.set(n.get().wrapping_add(1).max(1));
        n.get()
    })
}
