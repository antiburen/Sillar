//! Los sucesos que se avisan al sistema. Se llaman sin ningun cerrojo cogido y solo si alguien
//! escucha.

use std::sync::Arc;

use sillar_a11y::{Announcement, Changes, DocKey, NodeRef, Politeness};

use crate::ids::*;
use crate::model::{Element, Snapshot, Value};
use crate::provider::{Provider, SIMPLE, Shared, property, variant};
use crate::win::{self, Core};

/// Con mas padres cambiados que estos en un envio se avisa una vez de la ventana entera.
const MAX_STRUCTURE_EVENTS: usize = 16;
/// Nodos cambiados cuyas propiedades se comparan en un envio.
const MAX_PROPERTY_NODES: usize = 64;
/// Las que un lector anuncia sin que se las pregunten.
const WATCHED: [i32; 4] = [NAME, VALUE_VALUE, TOGGLE_STATE, IS_ENABLED];

const CHILDREN_INVALIDATED: i32 = 2;
const NOTIFICATION_OTHER: i32 = 4;
const PROCESSING_IMPORTANT_MOST_RECENT: i32 = 1;
const PROCESSING_ALL: i32 = 2;

fn listening(shared: &Shared) -> Option<&'static Core> {
    if !shared.is_active() {
        return None;
    }
    // SAFETY: sin argumentos.
    Core::get().ok().filter(|core| unsafe { (core.UiaClientsAreListening)() } != 0)
}

fn raise(core: &Core, shared: &Arc<Shared>, element: Element, event: i32) {
    let provider = Provider::new(shared.clone(), element);
    // SAFETY: proveedor vivo; el sistema toma las referencias que necesite.
    unsafe { (core.UiaRaiseAutomationEvent)(provider.ptr(SIMPLE), event) };
}

pub fn invoked(shared: &Arc<Shared>, element: Element) {
    if let Some(core) = listening(shared) {
        raise(core, shared, element, EVENT_INVOKED);
    }
}

fn structure(core: &Core, shared: &Arc<Shared>, element: Element) {
    let provider = Provider::new(shared.clone(), element);
    // SAFETY: proveedor vivo; con los hijos invalidados no hace falta identificador.
    unsafe { (core.UiaRaiseStructureChangedEvent)(provider.ptr(SIMPLE), CHILDREN_INVALIDATED, std::ptr::null_mut(), 0) };
}

fn property_changed(core: &Core, shared: &Arc<Shared>, element: Element, id: i32, old: &Value, new: &Value) {
    let provider = Provider::new(shared.clone(), element);
    let (old, new) = (variant(old), variant(new));
    // SAFETY: proveedor vivo; el sistema copia los dos valores.
    unsafe { (core.UiaRaiseAutomationPropertyChangedEvent)(provider.ptr(SIMPLE), id, old, new) };
    // SAFETY: salieron de `variant` y el sistema ya no los usa.
    unsafe {
        old.clear();
        new.clear();
    }
}

/// Lo que hay que avisar al pasar de `old` a `new`, la foto ya puesta.
pub fn changed(shared: &Arc<Shared>, old: &Snapshot, new: &Snapshot, doc: DocKey, changes: &Changes) {
    let Some(core) = listening(shared) else { return };

    // Un envio vacio, un documento que se va o uno nuevo arriba: se invalida todo.
    let empty = changes.added.is_empty() && changes.updated.is_empty() && changes.removed.is_empty() && !changes.focus;
    if empty && changes.scrolled.is_empty() && changes.announcements.is_empty() && !changes.selection
        || new.tree.document(doc).is_none()
        || old.tree.main_root() != new.tree.main_root()
    {
        structure(core, shared, Element::Window);
    } else {
        let mut parents: Vec<NodeRef> = changes.updated.iter().map(|&node| NodeRef { doc, node }).collect();
        // El marco del que cuelga un documento que acaba de llegar.
        if changes.added.contains(&sillar_a11y::NodeId::ROOT) {
            parents.extend(new.root_of(doc).and_then(|r| new.tree.parent(r)));
        }
        parents.retain(|&r| old.tree.node(r).is_some() && !old.tree.children(r).eq(new.tree.children(r)));
        if parents.len() > MAX_STRUCTURE_EVENTS {
            structure(core, shared, Element::Window);
        } else {
            for r in parents {
                structure(core, shared, Element::Node(r));
            }
        }
    }

    for &node in changes.updated.iter().take(MAX_PROPERTY_NODES) {
        let r = NodeRef { doc, node };
        if old.tree.node(r).is_none() || new.tree.node(r).is_none() {
            continue;
        }
        let element = Element::Node(r);
        for id in WATCHED {
            let (before, after) = (property(shared, old, element, id), property(shared, new, element, id));
            if before != after {
                property_changed(core, shared, element, id, &before, &after);
            }
        }
    }
    focus_moved(shared, old, new);
}

/// Avisa del foco si ha cambiado y el teclado esta en la ventana: sin el, el lector no debe moverse.
pub fn focus_moved(shared: &Arc<Shared>, old: &Snapshot, new: &Snapshot) {
    if old.focused() == new.focused() {
        return;
    }
    let Some(core) = listening(shared) else { return };
    if let Some(element) = new.focused().filter(|_| shared.window_focused()) {
        raise(core, shared, element, EVENT_FOCUS_CHANGED);
    }
}

pub fn announce(shared: &Arc<Shared>, announcement: &Announcement) {
    let Some(core) = listening(shared) else { return };
    let provider = Provider::new(shared.clone(), Element::Window);
    let processing = match announcement.politeness {
        Politeness::Polite => PROCESSING_ALL,
        Politeness::Assertive => PROCESSING_IMPORTANT_MOST_RECENT,
    };
    let (text, activity) = (win::bstr(&announcement.text), win::bstr("sillar-live"));
    // SAFETY: proveedor vivo y dos cadenas propias, que el sistema copia.
    unsafe { (core.UiaRaiseNotificationEvent)(provider.ptr(SIMPLE), NOTIFICATION_OTHER, processing, text, activity) };
    // SAFETY: nadie mas las tiene.
    unsafe {
        win::bstr_free(text);
        win::bstr_free(activity);
    }
}
