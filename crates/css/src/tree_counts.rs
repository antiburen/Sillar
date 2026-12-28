//! Posicion de cada elemento entre sus hermanos, para `sibling-index()` y `sibling-count()`, y lo
//! que hay que recalcular cuando los hermanos cambian.

use crate::context::TreePosition;
use crate::util::FastMap;
use sillar_dom::{Document, NodeId};
use std::cell::{Cell, RefCell};

/// Los hijos elemento de un padre: el indice de cada uno (desde 1).
type Places = std::rc::Rc<FastMap<NodeId, u32>>;

/// Quien pidio la posicion, bajo su padre. `true`: se recalcula con su subarbol (un contenedor de
/// consultas cuya condicion la usa).
pub(crate) type Counting = FastMap<NodeId, FastMap<NodeId, bool>>;

/// Posiciones que se van pidiendo en una pasada de estilo.
pub(crate) struct TreeCounts<'a> {
    doc: &'a Document,
    /// Elemento que se esta calculando.
    pub node: Cell<Option<NodeId>>,
    /// Profundidad de su arbol de sombra: las reglas de arboles menos profundos no ven su posicion.
    pub depth: Cell<u8>,
    /// Alguien la pidio desde la ultima vez que se miro.
    pub used: Cell<bool>,
    /// Los elementos que la pidieron en esta pasada, para recordarlos.
    pub users: RefCell<Vec<(NodeId, bool)>>,
    parents: RefCell<FastMap<NodeId, Places>>,
}

impl<'a> TreeCounts<'a> {
    pub fn new(doc: &'a Document) -> Self {
        Self { doc, node: Cell::new(None), depth: Cell::new(0), used: Cell::new(false), users: RefCell::default(), parents: RefCell::default() }
    }

    /// Indice de `node` entre sus hermanos elemento y cuantos son. Cada padre se recorre una vez
    /// por pasada: pedirlo en todos los hijos de una lista larga cuesta lo que la lista.
    fn of(&self, node: NodeId) -> (u32, u32) {
        let Some(parent) = self.doc.get(node).and_then(|n| n.parent()) else { return (1, 1) };
        let known = self.parents.borrow().get(&parent).cloned();
        let places = known.unwrap_or_else(|| {
            let elements = self.doc.children(parent).filter(|c| self.doc.element(*c).is_some());
            let places = Places::new(elements.zip(1..).collect());
            self.parents.borrow_mut().insert(parent, places.clone());
            places
        });
        places.get(&node).map_or((1, 1), |&i| (i, places.len() as u32))
    }

    /// La posicion de otro elemento (el contenedor de una consulta); `asked` queda puesto si se usa.
    pub fn at<'t>(&'t self, node: NodeId, asked: &'t Cell<bool>) -> At<'t, 'a> {
        At { counts: self, node, asked }
    }

    /// Apunta en `into` quienes la pidieron.
    pub fn remember(&self, into: &mut Counting) {
        for (node, subtree) in self.users.borrow_mut().drain(..) {
            let Some(parent) = self.doc.get(node).and_then(|n| n.parent()) else { continue };
            *into.entry(parent).or_default().entry(node).or_insert(false) |= subtree;
        }
    }
}

impl TreePosition for TreeCounts<'_> {
    fn position(&self) -> (u32, u32) {
        self.used.set(true);
        self.node.get().map_or((0, 0), |n| self.of(n))
    }
}

pub(crate) struct At<'t, 'a> {
    counts: &'t TreeCounts<'a>,
    node: NodeId,
    asked: &'t Cell<bool>,
}

impl TreePosition for At<'_, '_> {
    fn position(&self) -> (u32, u32) {
        self.asked.set(true);
        self.counts.of(self.node)
    }
}
