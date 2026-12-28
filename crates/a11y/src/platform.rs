//! Lo que implementa cada sistema (UI Automation, AT-SPI) para ensenar el arbol a un lector.

use crate::{Announcement, Changes, DocKey, NodeRef, Position, TabTree};

/// Lo que pide el lector. Vuelve al renderer por el canal del navegador, que comprueba que el nodo
/// sigue ahi.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Focus,
    /// Lo mismo que pulsar con el raton.
    Press,
    SetValue(Box<str>),
    Increment,
    Decrement,
    Expand,
    Collapse,
    ScrollIntoView,
    /// De `anchor` a `focus`, en nodos del documento del pedido.
    Select {
        anchor: Position,
        focus: Position,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActionRequest {
    pub target: NodeRef,
    pub action: Action,
}

/// Por donde salen las acciones; puede llamarse desde otro hilo.
pub type ActionSink = Box<dyn Fn(ActionRequest) + Send + Sync>;

pub trait Platform {
    /// Cambio un documento de la pestana. Se llama con el arbol ya al dia.
    fn update(&mut self, tree: &TabTree, doc: DocKey, changes: &Changes);
    /// El foco de la pestana esta en `node`.
    fn focus(&mut self, tree: &TabTree, node: Option<NodeRef>);
    /// La pulsacion de `node` que pidio el lector ya esta hecha. La llama quien la ejecuta, nunca desde el
    /// canal de acciones: avisar dentro de la propia peticion puede no volver.
    fn invoked(&mut self, node: NodeRef);
    fn announce(&mut self, announcement: &Announcement);
    fn set_actions(&mut self, sink: ActionSink);
    /// La pestana o la ventana se va: el sistema no debe volver a preguntar por ella.
    fn close(&mut self);
    /// Si alguien ha preguntado desde la ultima llamada o hay quien escucha los sucesos.
    fn heard(&mut self) -> bool {
        true
    }
    /// Nadie pregunta: soltar lo que se tiene. `wake` se llama, desde cualquier hilo, con la
    /// siguiente pregunta.
    fn sleep(&mut self, wake: std::sync::Arc<dyn Fn() + Send + Sync>) {
        let _ = wake;
    }
}
