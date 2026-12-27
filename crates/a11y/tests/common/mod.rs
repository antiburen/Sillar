//! Ayudas de las pruebas.
#![allow(dead_code)]

use sillar_a11y::{Change, DocTree, NodeData, NodeId, Role, Room};

pub fn node(id: u32, data: NodeData) -> Change {
    Change::Node(NodeId(id), data)
}

pub fn element(role: Role, children: &[u32]) -> NodeData {
    NodeData::new(role).children(children)
}

pub fn document(children: &[u32]) -> NodeData {
    element(Role::Document, children)
}

pub fn tree(changes: Vec<Change>) -> DocTree {
    let mut t = DocTree::new();
    t.apply(changes, Room::default()).unwrap();
    t
}

/// El arbol es un arbol: todo cuelga de la raiz, una sola vez, y las cuentas salen.
pub fn check(t: &DocTree) {
    let mut seen = 0;
    let mut bytes = 0;
    let mut stack = vec![NodeId::ROOT];
    while let Some(id) = stack.pop() {
        let Some(n) = t.node(id) else {
            assert!(t.is_empty(), "falta {id:?}");
            break;
        };
        seen += 1;
        assert!(seen <= t.len(), "un nodo se alcanza dos veces");
        bytes += n.data().cost() + n.children().len() * 4;
        assert!(n.depth() < sillar_a11y::limits::MAX_DEPTH);
        for (i, &child) in n.children().iter().enumerate() {
            let c = t.node(child).expect("hijo que no esta");
            assert_eq!((c.parent(), c.index_in_parent(), c.depth()), (Some(id), i, n.depth() + 1), "{child:?}");
            stack.push(child);
        }
    }
    assert_eq!(seen, t.len(), "nodos sueltos");
    assert_eq!(bytes, t.bytes());
    if let Some(f) = t.focus() {
        assert!(t.node(f).is_some());
    }
    if let Some(s) = t.selection() {
        assert!(t.node(s.anchor.node).is_some() && t.node(s.focus.node).is_some());
    }
}
