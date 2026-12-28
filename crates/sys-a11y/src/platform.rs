//! La implementacion de [`Platform`] de una ventana de `sillar-sys`.

use std::collections::HashSet;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;

use sillar_a11y::{ActionSink, Announcement, Changes, DocKey, NodeRef, Platform, TabTree};
use sillar_sys::window::{AccessibilityRequest, Window};

use crate::events;
use crate::model::{Element, Snapshot};
use crate::provider::{Provider, SIMPLE, Shared};
use crate::win::Core;

/// Lo que los lectores de pantalla ven de una ventana. Vive en el hilo de la ventana; al soltarlo (o
/// al destruirse la ventana) deja de contestar.
///
/// Los documentos son interfaz del programa salvo los que se digan paginas con
/// [`Uia::set_web_document`]. Mientras nadie pregunte, [`Platform::update`] no hace nada: el aviso
/// de la primera pregunta es el momento de construir el arbol y mandarlo.
pub struct Uia {
    pub(crate) shared: Arc<Shared>,
    web: Arc<HashSet<DocKey>>,
    /// El foco que se ha dicho; si no se ha dicho ninguno, el del arbol.
    focus: Option<Option<NodeRef>>,
    /// No sale del hilo de la ventana.
    thread: PhantomData<Rc<()>>,
}

impl Uia {
    /// Contesta por `window`. `on_first_query` se llama una vez, desde el procedimiento de ventana y
    /// antes de contestar la primera pregunta: solo debe apuntarlo y despertar al bucle. Tras
    /// [`Platform::sleep`] avisa lo que se le dio a este.
    pub fn new(window: &Window, on_first_query: Box<dyn Fn()>) -> Uia {
        let shared = Arc::new(Shared::new(window.raw_hwnd()));
        let hook = shared.clone();
        window.set_accessibility_hook(Some(Rc::new(move |request| match request {
            AccessibilityRequest::Root { wparam, lparam } => {
                if hook.is_dead() {
                    return None;
                }
                let core = Core::get().ok()?;
                if hook.activate() {
                    on_first_query();
                }
                hook.touch();
                let root = Provider::new(hook.clone(), Element::Window);
                // SAFETY: los parametros son los de este `WM_GETOBJECT` y el proveedor esta vivo; el
                // sistema toma su propia referencia.
                Some(unsafe { (core.UiaReturnRawElementProvider)(hook.hwnd(), wparam, lparam, root.ptr(SIMPLE)) })
            }
            AccessibilityRequest::Destroyed => {
                hook.disconnect();
                None
            }
        })));
        Uia { shared, web: Arc::default(), focus: None, thread: PhantomData }
    }

    /// `doc` es una pagina: se presenta como espera el lector que sea una pagina.
    pub fn set_web_document(&mut self, doc: DocKey) {
        Arc::make_mut(&mut self.web).insert(doc);
    }

    /// Alguien ha preguntado y la ventana sigue: merece la pena mantener el arbol.
    pub fn is_active(&self) -> bool {
        self.shared.is_active()
    }

    fn take(&self, tree: &TabTree) -> Arc<Snapshot> {
        let focus = self.focus.unwrap_or_else(|| tree.focus());
        Arc::new(Snapshot { tree: tree.snapshot(), web: self.web.clone(), focus })
    }
}

impl Platform for Uia {
    fn update(&mut self, tree: &TabTree, doc: DocKey, changes: &Changes) {
        if tree.document(doc).is_none() && self.web.contains(&doc) {
            Arc::make_mut(&mut self.web).remove(&doc);
        }
        if !self.shared.is_active() {
            return;
        }
        if changes.focus {
            // El arbol sabe mas que lo dicho antes.
            self.focus = None;
        }
        let new = self.take(tree);
        let old = self.shared.replace(new.clone());
        events::changed(&self.shared, &old, &new, doc, changes);
    }

    fn focus(&mut self, tree: &TabTree, node: Option<NodeRef>) {
        self.focus = Some(node);
        if !self.shared.is_active() {
            return;
        }
        let new = self.take(tree);
        let old = self.shared.replace(new.clone());
        events::focus_moved(&self.shared, &old, &new);
    }

    fn invoked(&mut self, node: NodeRef) {
        events::invoked(&self.shared, Element::Node(node));
    }

    fn announce(&mut self, announcement: &Announcement) {
        events::announce(&self.shared, announcement);
    }

    fn set_actions(&mut self, sink: ActionSink) {
        if !self.shared.is_dead() {
            self.shared.set_actions(sink);
        }
    }

    fn close(&mut self) {
        self.shared.disconnect();
    }

    fn heard(&mut self) -> bool {
        // SAFETY: sin parametros ni punteros.
        let listening = Core::get().is_ok_and(|core| unsafe { (core.UiaClientsAreListening)() } != 0);
        self.shared.take_queried() || listening
    }

    fn sleep(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.focus = None;
        self.shared.sleep(wake);
    }
}

impl Drop for Uia {
    fn drop(&mut self) {
        self.close();
    }
}
