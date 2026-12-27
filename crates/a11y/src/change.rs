//! Lo que puede pasar en un documento y lo que queda dicho tras aplicarlo.

use crate::{NodeData, NodeId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Politeness {
    Polite,
    Assertive,
}

/// Algo que el lector debe decir aunque el foco no este ahi.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announcement {
    pub text: Box<str>,
    pub politeness: Politeness,
}

/// Un punto entre caracteres: en un texto, un byte en frontera de caracter; en un secreto, un
/// caracter; en otro nodo, un indice de hijo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub node: NodeId,
    pub offset: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Position,
    /// Donde esta el cursor.
    pub focus: Position,
}

/// Un cambio. Un nodo se quita dejando de nombrarlo en los hijos de su padre; uno que cambia de
/// padre se manda entero, con todo lo suyo.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Un nodo nuevo o como ha quedado.
    Node(NodeId, NodeData),
    Focus(Option<NodeId>),
    Selection(Option<Selection>),
    /// Cuanto se ha desplazado un nodo que desplaza.
    Scroll {
        node: NodeId,
        x: f32,
        y: f32,
    },
    Announce(Announcement),
}

/// Lo que cambio al aplicar, para los sucesos del sistema. Un nodo movido sale en `removed` y en
/// `added`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes {
    pub added: Vec<NodeId>,
    pub updated: Vec<NodeId>,
    pub removed: Vec<NodeId>,
    pub scrolled: Vec<NodeId>,
    pub focus: bool,
    pub selection: bool,
    pub announcements: Vec<Announcement>,
}
