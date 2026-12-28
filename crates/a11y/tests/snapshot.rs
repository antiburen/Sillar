//! La foto que contesta a los lectores desde otros hilos, y la prueba de punteria.
#![forbid(unsafe_code)]

mod common;

use common::{document, element, node};
use sillar_a11y::{Change, DocKey, DumpOptions, NodeData, NodeId, NodeRef, Rect, Role, States, TabTree};

fn at(role: Role, rect: (f32, f32, f32, f32), children: &[u32]) -> NodeData {
    element(role, children).at(Rect::new(rect.0, rect.1, rect.2, rect.3))
}

fn refer(doc: u64, id: u32) -> NodeRef {
    NodeRef { doc: DocKey(doc), node: NodeId(id) }
}

/// Un documento con una caja que desplaza, un nodo fijo y un marco con otro documento.
fn tab() -> TabTree {
    let mut tab = TabTree::new();
    tab.add_document(DocKey(1));
    tab.add_document(DocKey(2));
    tab.set_main(DocKey(1));
    tab.apply(
        DocKey(1),
        [
            node(1, document(&[2, 3, 6]).state(States::SCROLLS)),
            node(2, at(Role::Group, (10.0, 100.0, 200.0, 100.0), &[4, 5]).state(States::SCROLLS)),
            node(4, at(Role::Button, (0.0, 0.0, 50.0, 20.0), &[])),
            node(5, at(Role::Button, (0.0, 150.0, 50.0, 20.0), &[])),
            node(3, at(Role::Iframe, (300.0, 100.0, 100.0, 100.0), &[])),
            node(6, at(Role::Button, (0.0, 0.0, 30.0, 30.0), &[]).state(States::FIXED)),
        ],
        0,
    )
    .unwrap();
    tab.apply(DocKey(2), [node(1, document(&[2])), node(2, at(Role::Link, (5.0, 5.0, 500.0, 20.0), &[]))], 0).unwrap();
    assert!(tab.attach(refer(1, 3), DocKey(2), (2.0, 2.0)));
    tab
}

#[test]
fn hit_testing_follows_scroll_clipping_fixed_nodes_and_frames() {
    let mut tab = tab();
    assert_eq!(tab.hit_test(11.0, 101.0), Some(refer(1, 4)));
    // El segundo boton esta fuera de lo que ensena la caja: no se toca.
    assert_eq!(tab.hit_test(11.0, 251.0), None);
    assert_eq!(tab.hit_test(1.0, 1.0), Some(refer(1, 6)));
    // Dentro del marco: 300 + 2 + 5.
    assert_eq!(tab.hit_test(308.0, 108.0), Some(refer(2, 2)));
    assert_eq!(tab.hit_test(303.0, 180.0), Some(refer(1, 3)));
    // El enlace es mas ancho que el marco, que lo recorta.
    assert_eq!(tab.hit_test(450.0, 108.0), None);
    tab.apply(DocKey(1), [Change::Scroll { node: NodeId(2), x: 0.0, y: 100.0 }], 0).unwrap();
    assert_eq!(tab.hit_test(11.0, 151.0), Some(refer(1, 5)));
    assert_eq!(tab.hit_test(11.0, 101.0), Some(refer(1, 2)));
    // Donde dice `bounds` que esta cada nodo, ahi se encuentra.
    for r in [refer(1, 5), refer(1, 6), refer(2, 2), refer(1, 3)] {
        let b = tab.bounds(r).unwrap();
        assert_eq!(tab.hit_test(b.x + 0.5, b.y + 0.5), Some(r), "{r:?}");
    }
    assert_eq!(TabTree::new().hit_test(0.0, 0.0), None);
}

#[test]
fn a_snapshot_does_not_change_with_the_tree() {
    let mut tab = tab();
    let dump = |t: &TabTree| t.dump(t.main_root().unwrap(), DumpOptions::default());
    let before = dump(&tab);
    let shot = tab.snapshot();
    assert_eq!(dump(&shot), before);
    // Se quita la caja, se cambia un nodo, se reordena y se desplaza.
    tab.apply(
        DocKey(1),
        [
            node(1, document(&[6, 3]).state(States::SCROLLS)),
            node(6, at(Role::Button, (0.0, 0.0, 30.0, 30.0), &[]).name("otro")),
            Change::Scroll { node: NodeId::ROOT, x: 0.0, y: 10.0 },
        ],
        0,
    )
    .unwrap();
    tab.remove_document(DocKey(2));
    assert_ne!(dump(&tab), before);
    assert_eq!(dump(&shot), before);
    assert_eq!(shot.len(), 8);
    assert_eq!(shot.node(refer(1, 6)).unwrap().index_in_parent(), 2);
    assert_eq!(tab.node(refer(1, 6)).unwrap().index_in_parent(), 0);
    assert_eq!(shot.parent(refer(2, 1)), Some(refer(1, 3)));
}
