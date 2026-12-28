//! Lo que manda un renderer que miente.

#![forbid(unsafe_code)]

mod common;

use common::{check, document, element, node, tree};
use sillar_a11y::limits::*;
use sillar_a11y::{
    Announcement, Change, Content, DocKey, DocTree, Error, IntKey, NodeData, NodeId, Politeness, Position, Range, Rect, Relation, Role, Room, Selection,
    States, StrKey, TabTree, TextLine, TextRun, decode, encode,
};

fn refused(changes: Vec<Change>) -> Error {
    let mut t = DocTree::new();
    let e = t.apply(changes, Room::default()).expect_err("se ha aceptado");
    assert!(t.is_empty() && t.bytes() == 0, "tras un error no queda nada");
    e
}

/// Sobre un arbol que ya esta: raiz (1) con un grupo (2) que tiene un boton (3), y otro grupo (4).
fn base() -> DocTree {
    tree(vec![node(1, document(&[2, 4])), node(2, element(Role::Group, &[3])), node(3, element(Role::Button, &[])), node(4, element(Role::Group, &[]))])
}

fn refused_on_base(changes: Vec<Change>) -> Error {
    let mut t = base();
    let e = t.apply(changes, Room::default()).expect_err("se ha aceptado");
    assert!(t.is_empty() && t.bytes() == 0);
    e
}

fn kept(role: Role) -> NodeData {
    let mut n = NodeData::new(role);
    n.content = Content::Element { value: None, range: None, children: None };
    n
}

#[test]
fn the_shape_must_be_a_tree() {
    let g = |c: &[u32]| element(Role::Group, c);
    assert_eq!(refused(vec![node(1, document(&[2])), node(1, document(&[])), node(2, g(&[]))]), Error::Duplicate);
    assert_eq!(refused(vec![node(1, document(&[2, 2])), node(2, g(&[]))]), Error::TwoParents);
    assert_eq!(refused(vec![node(1, document(&[2, 3])), node(2, g(&[3])), node(3, g(&[]))]), Error::TwoParents);
    assert_eq!(refused(vec![node(1, document(&[2])), node(2, g(&[1]))]), Error::Root);
    assert_eq!(refused(vec![node(1, g(&[]))]), Error::Root);
    assert_eq!(refused(vec![node(2, g(&[]))]), Error::Orphan);
    assert_eq!(refused(vec![node(1, document(&[])), node(2, g(&[]))]), Error::Orphan);
    // Ciclos sueltos, de uno y de dos.
    assert_eq!(refused(vec![node(1, document(&[])), node(2, g(&[2]))]), Error::Orphan);
    assert_eq!(refused(vec![node(1, document(&[])), node(2, g(&[3])), node(3, g(&[2]))]), Error::Orphan);
    assert_eq!(refused(vec![node(1, document(&[9]))]), Error::MissingChild);
    assert_eq!(refused(vec![node(1, document(&[2])), node(2, kept(Role::Group))]), Error::Malformed);
    assert_eq!(refused(vec![node(0, g(&[]))]), Error::Malformed);
    assert_eq!(refused(vec![node(1, document(&[0]))]), Error::MissingChild);
}

#[test]
fn an_update_cannot_bend_the_tree() {
    let g = |c: &[u32]| element(Role::Group, c);
    // Se lleva el boton sin mandarlo, o mandandolo, sin que su padre lo suelte.
    assert_eq!(refused_on_base(vec![node(4, g(&[3]))]), Error::TwoParents);
    assert_eq!(refused_on_base(vec![node(4, g(&[3])), node(3, g(&[]))]), Error::TwoParents);
    // El padre lo suelta pero llega solo como referencia.
    assert_eq!(refused_on_base(vec![node(2, g(&[])), node(4, g(&[3]))]), Error::MissingChild);
    // Un nodo que se mete debajo de si mismo.
    assert_eq!(refused_on_base(vec![node(2, g(&[2, 3]))]), Error::TwoParents);
    assert_eq!(refused_on_base(vec![node(1, document(&[4])), node(2, g(&[2]))]), Error::Orphan);
    // Un ciclo con lo que ya estaba: el grupo bajo su propio boton.
    assert_eq!(refused_on_base(vec![node(1, document(&[4])), node(3, g(&[2])), node(2, g(&[3]))]), Error::Orphan);
    // Cambiar algo que se quita en el mismo envio.
    assert_eq!(refused_on_base(vec![node(1, document(&[4])), node(3, g(&[]))]), Error::Orphan);
    assert_eq!(refused_on_base(vec![node(1, document(&[4])), node(2, g(&[3]))]), Error::Orphan);
    // Quedarse con hijos de lo que se ha ido.
    assert_eq!(refused_on_base(vec![node(2, g(&[])), node(4, g(&[2])), node(2, g(&[]))]), Error::Duplicate);
    assert_eq!(refused_on_base(vec![node(1, document(&[4])), node(4, g(&[2])), node(2, g(&[3]))]), Error::MissingChild);
    assert_eq!(refused_on_base(vec![node(1, kept(Role::Group))]), Error::Root);
}

#[test]
fn moving_a_subtree_with_everything_is_fine() {
    let mut t = base();
    let g = |c: &[u32]| element(Role::Group, c);
    t.apply([node(1, document(&[4])), node(4, g(&[2])), node(2, g(&[3])), node(3, element(Role::Button, &[]))], Room::default()).unwrap();
    check(&t);
    // Y darle la vuelta: el nieto pasa a ser el padre.
    t.apply([node(1, document(&[4])), node(4, g(&[3])), node(3, g(&[2])), node(2, g(&[]))], Room::default()).unwrap();
    check(&t);
    assert_eq!(t.node(NodeId(2)).unwrap().depth(), 3);
}

/// Una cadena de `n` nodos, con la raiz.
fn chain(n: u32) -> Vec<Change> {
    (1..=n).map(|i| node(i, element(if i == 1 { Role::Document } else { Role::Group }, &(i < n).then_some(i + 1).into_iter().collect::<Vec<_>>()))).collect()
}

#[test]
fn depth_is_bounded() {
    let max = MAX_DEPTH as u32;
    let mut t = tree(chain(max));
    check(&t);
    assert_eq!(refused(chain(max + 1)), Error::TooDeep);
    // Tampoco creciendo poco a poco.
    let grow = vec![node(max, element(Role::Group, &[max + 1])), node(max + 1, element(Role::Group, &[]))];
    assert_eq!(t.apply(grow, Room::default()), Err(Error::TooDeep));
    // Una cadena enorme en un ciclo no se recorre por recursion.
    let mut ring: Vec<Change> = (2..100_000).map(|i| node(i, element(Role::Group, &[i + 1]))).collect();
    ring.push(node(100_000, element(Role::Group, &[2])));
    ring.push(node(1, document(&[])));
    assert_eq!(refused(ring), Error::Orphan);
}

#[test]
fn nodes_and_text_are_bounded() {
    let many = |n: u32| {
        let ids: Vec<u32> = (2..=n).collect();
        let mut v = vec![node(1, document(&ids))];
        v.extend(ids.iter().map(|&i| node(i, element(Role::Group, &[]))));
        v
    };
    let mut t = tree(many(MAX_NODES_PER_DOC as u32));
    assert_eq!(t.len(), MAX_NODES_PER_DOC);
    assert_eq!(refused(many(MAX_NODES_PER_DOC as u32 + 1)), Error::TooMany);
    // Uno mas, por partes.
    let last = MAX_NODES_PER_DOC as u32 + 1;
    let more = vec![node(2, element(Role::Group, &[last])), node(last, element(Role::Group, &[]))];
    assert_eq!(t.apply(more, Room::default()), Err(Error::TooMany));

    let text = "a".repeat(MAX_NODE_TEXT);
    let runs = (MAX_TEXT_PER_DOC / MAX_NODE_TEXT) as u32;
    let texts = |n: u32| {
        let ids: Vec<u32> = (2..n + 2).collect();
        let mut v = vec![node(1, document(&ids))];
        v.extend(ids.iter().map(|&i| node(i, NodeData::text(&text))));
        v
    };
    check(&tree(texts(runs)));
    assert_eq!(refused(texts(runs + 1)), Error::TooMany);
    // Los puntos de los secretos cuentan como texto.
    let ids: Vec<u32> = (2..102).collect();
    let mut secrets = vec![node(1, document(&ids))];
    secrets.extend(ids.iter().map(|&i| node(i, NodeData::secret(Role::TextBox, MAX_SECRET))));
    assert_eq!(refused(secrets), Error::TooMany);
}

#[test]
fn a_full_tab_is_not_a_lie() {
    let mut t = DocTree::new();
    let room = Room { nodes: 2, bytes: 1 << 20 };
    let three = vec![node(1, document(&[2, 3])), node(2, element(Role::Group, &[])), node(3, element(Role::Group, &[]))];
    let e = t.apply(three.clone(), room).unwrap_err();
    assert_eq!((e, e.is_hostile(), t.len()), (Error::TabFull, false, 0));
    let e = t.apply(three, Room { nodes: 10, bytes: 100 }).unwrap_err();
    assert_eq!(e, Error::TabFull);
    assert!(Error::Orphan.is_hostile() && !Error::UnknownDocument.is_hostile());

    // Entre varios documentos: 64 MiB en la pestana.
    let mut tab = TabTree::new();
    let mut big = vec![node(1, document(&(2..202).collect::<Vec<_>>()))];
    big.extend((2..202).map(|i| node(i, element(Role::Button, &[]).name(&"n".repeat(MAX_STRING)))));
    let mut full = None;
    for d in 0..10 {
        tab.add_document(DocKey(d));
        if let Err(e) = tab.apply(DocKey(d), big.clone(), 0) {
            full = Some((d, e));
            break;
        }
    }
    assert_eq!(full, Some((5, Error::TabFull)));
    assert!(tab.bytes() <= MAX_BYTES_PER_TAB && tab.len() == 5 * 201);
    assert_eq!(tab.apply(DocKey(99), [], 0), Err(Error::UnknownDocument));
    (0..10).for_each(|d| tab.remove_document(DocKey(d)));
    assert_eq!((tab.len(), tab.bytes()), (0, 0));
}

#[test]
fn what_one_node_says_is_bounded() {
    let one = |d: NodeData| refused(vec![node(1, document(&[2])), node(2, d)]);
    let b = || NodeData::new(Role::Button);
    assert_eq!(one(b().name(&"x".repeat(MAX_STRING + 1))), Error::TooLong);
    assert_eq!(one(b().value(&"x".repeat(MAX_STRING + 1))), Error::TooLong);
    assert_eq!(one(b().name("a").name("b")), Error::Duplicate);
    assert_eq!(one(b().int(IntKey::Level, 1).int(IntKey::Level, 1)), Error::Duplicate);
    let to = vec![NodeId(1); MAX_RELATIONS / 2 + 1];
    assert_eq!(one(b().related(Relation::Controls, &to).related(Relation::Details, &to)), Error::TooLong);
    for bad in [f32::NAN, f32::INFINITY, -f32::INFINITY, 2e9] {
        assert_eq!(one(b().at(Rect::new(bad, 0.0, 1.0, 1.0))), Error::Number);
        assert_eq!(one(b().at(Rect::new(0.0, 0.0, bad, 1.0))), Error::Number);
        assert_eq!(refused(vec![node(1, document(&[])), Change::Scroll { node: NodeId(1), x: bad, y: 0.0 }]), Error::Number);
    }
    assert_eq!(one(b().at(Rect::new(0.0, 0.0, -1.0, 1.0))), Error::Number);
    let mut slider = b();
    slider.content =
        Content::Element { value: None, range: Some(Box::new(Range { now: Some(f64::NAN), min: None, max: None, step: None })), children: Some(vec![]) };
    assert_eq!(one(slider), Error::Number);
    assert_eq!(one(NodeData::secret(Role::TextBox, MAX_SECRET + 1)), Error::TooLong);
    assert_eq!(one(NodeData::text(&"x".repeat(MAX_NODE_TEXT + 1))), Error::TooLong);
    let mut wrong = NodeData::text("a");
    wrong.role = Role::Button;
    assert_eq!(one(wrong), Error::Malformed);
    let mut wrong = b();
    wrong.role = Role::Text;
    assert_eq!(one(wrong), Error::Malformed);
    let lines = |v: &[(u32, u32)]| {
        let mut n = NodeData::text("añ");
        let lines = v.iter().map(|&(start, end)| TextLine { start, end, new_line: true, rect: Rect::default() }).collect();
        n.content = Content::Text(TextRun { text: "añ".into(), lines });
        n
    };
    for bad in [&[(0, 2)][..], &[(2, 3)], &[(0, 4)], &[(1, 0)], &[(0, 3), (1, 3)]] {
        assert_eq!(one(lines(bad)), Error::Number, "{bad:?}");
    }
    assert_eq!(one(lines(&[(0, 0); 5])), Error::TooLong);
}

#[test]
fn references_must_exist() {
    let at = |node, offset| Position { node: NodeId(node), offset };
    let select = |a, f| Change::Selection(Some(Selection { anchor: a, focus: f }));
    assert_eq!(refused_on_base(vec![Change::Focus(Some(NodeId(9)))]), Error::Reference);
    assert_eq!(refused_on_base(vec![Change::Scroll { node: NodeId(9), x: 0.0, y: 0.0 }]), Error::Reference);
    assert_eq!(refused_on_base(vec![select(at(9, 0), at(1, 0))]), Error::Reference);
    assert_eq!(refused_on_base(vec![select(at(1, 0), at(1, 3))]), Error::Reference);
    assert_eq!(refused(vec![node(1, document(&[2])), node(2, NodeData::text("ñ")), select(at(2, 1), at(2, 1))]), Error::Reference);
    assert_eq!(refused(vec![node(1, document(&[2])), node(2, NodeData::secret(Role::TextBox, 2)), select(at(2, 3), at(2, 0))]), Error::Reference);
    let long = Change::Announce(Announcement { text: "x".repeat(MAX_ANNOUNCEMENT + 1).into(), politeness: Politeness::Polite });
    assert_eq!(refused(vec![long]), Error::TooLong);
}

/// Cabecera, y un cambio de nodo hasta antes de sus propiedades.
fn header() -> Vec<u8> {
    let mut v = vec![1, 0, 1, 2, Role::Button as u8, 0];
    v.extend([0; 16]);
    v
}

fn read(bytes: &[u8]) -> Result<(), Error> {
    decode(bytes)?.try_for_each(|c| c.map(|_| ()))
}

#[test]
fn bytes_that_lie() {
    let huge = [0xff, 0xff, 0xff, 0xff, 0x0f];
    // Cuentas enormes: se rechazan sin reservar nada.
    for tail in [
        &huge[..],                                 // propiedades
        &[[0, 0].as_slice(), &huge].concat()[..1], // ninguna, y se corta
        &[[0, 16].as_slice(), &huge].concat(),     // hijos
        &[[1, 0].as_slice(), &huge].concat(),      // nombre
        &[[1, 18].as_slice(), &huge].concat(),     // relacion
        &[[0, 1, 0].as_slice(), &huge].concat(),   // lineas de un texto vacio
    ] {
        let mut m = header();
        m.extend(tail);
        assert!(read(&m).is_err(), "{tail:?}");
    }
    let mut m = header();
    m.extend([1, 0, 2, 0xc3, 0x28, 0]);
    assert_eq!(read(&m), Err(Error::Utf8));
    let with = |tail: &[u8]| {
        let mut m = header();
        m.extend(tail);
        read(&m)
    };
    assert_eq!(with(&[0, 16, 0]), Ok(()));
    assert_eq!(with(&[0, 16, 1, 0]), Err(Error::Malformed), "id 0");
    assert_eq!(with(&[1, 99, 0]), Err(Error::Malformed), "propiedad desconocida");
    assert_eq!(with(&[0, 3]), Err(Error::Malformed), "contenido desconocido");
    assert_eq!(with(&[0, 32]), Err(Error::Malformed), "bandera desconocida");
    assert_eq!(read(&[1, 0, 9]), Err(Error::Malformed), "cambio desconocido");
    assert_eq!(read(&[2, 0]), Err(Error::Malformed), "version");
    assert_eq!(read(&[1, 2]), Err(Error::Malformed), "banderas");
    assert_eq!(read(&[1]), Err(Error::Truncated));
    assert_eq!(read(&[1, 0, 2, 0xff, 0xff, 0xff, 0xff, 0xff]), Err(Error::Truncated));
    assert_eq!(read(&[[1, 0, 2].as_slice(), &[0xff; 11]].concat()), Err(Error::Malformed), "numero sin fin");
    assert_eq!(read(&[1, 0, 2, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01]), Err(Error::Number), "id que no cabe");
    let mut bad = header();
    bad[4] = 255;
    assert_eq!(read(&bad), Err(Error::Malformed), "rol");
    let mut bad = header();
    bad.splice(5..6, [0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01]);
    assert_eq!(read(&bad), Err(Error::Malformed), "estados");
    assert_eq!(read(&vec![1; MAX_MESSAGE + 1]), Err(Error::MessageTooBig));
    let big = node(1, document(&(2..400_000).collect::<Vec<_>>()));
    assert_eq!(encode(&[big]), Err(Error::MessageTooBig));
    assert_eq!(States::from_bits(1 << 63), None);
    assert_eq!(States::from_bits(6 << 32), None);
}

#[test]
fn a_bad_message_empties_the_document() {
    let good = encode(&[node(1, document(&[2])), node(2, element(Role::Button, &[]).str(StrKey::Url, "u"))]).unwrap().concat();
    let mut t = DocTree::new();
    t.receive(&good, Room::default()).unwrap();
    assert_eq!(t.receive(&[1, 0, 9], Room::default()), Err(Error::Malformed));
    assert!(t.is_empty() && t.bytes() == 0);
    // A medias de un envio de varios: tampoco queda nada.
    let mut first = good.clone();
    first[1] = 1;
    assert_eq!(t.receive(&first, Room::default()), Ok(None));
    assert!(t.bytes() > 0);
    assert_eq!(t.receive(&[1, 0, 9], Room::default()), Err(Error::Malformed));
    assert_eq!(t.bytes(), 0);
    // Y lo pendiente no se puede acumular sin fin.
    assert_eq!(t.receive(&first, Room::default()), Ok(None));
    assert_eq!(t.receive(&first, Room::default()), Err(Error::Duplicate));
}

/// El coste se cuenta en nodos y enlaces mirados, no en tiempo.
#[test]
fn work_is_linear_in_what_is_received() {
    let ids: Vec<u32> = (10..20_010).collect();
    let mut first = vec![node(1, document(&[2, 3])), node(2, element(Role::List, &ids)), node(3, element(Role::Group, &[]))];
    first.extend(ids.iter().map(|&i| node(i, element(Role::ListItem, &[]))));
    let mut t = tree(first.clone());
    assert!(t.work() <= 4 * first.len() as u64 + 2 * ids.len() as u64, "{}", t.work());

    // Cambiar una hoja, o el propio nodo de la lista sin decir sus hijos, no los recorre.
    let before = t.work();
    for i in 0..1000 {
        let mut list = kept(Role::List);
        list.props.push(sillar_a11y::Prop::Int(IntKey::SetSize, i));
        t.apply([node(10, element(Role::ListItem, &[]).name("x")), node(2, list)], Room::default()).unwrap();
    }
    assert!(t.work() - before <= 1000 * 8, "{}", t.work() - before);
    // Ni nada de otra rama.
    let before = t.work();
    for _ in 0..1000 {
        t.apply([node(3, element(Role::Group, &[30_000])), node(30_000, element(Role::Group, &[]))], Room::default()).unwrap();
        t.apply([node(3, element(Role::Group, &[]))], Room::default()).unwrap();
    }
    assert!(t.work() - before <= 1000 * 10, "{}", t.work() - before);
    check(&t);

    // Deshacer y rehacer lo grande: se paga lo que se quita una vez.
    let before = t.work();
    let mut received = 0;
    for _ in 0..20 {
        t.apply([node(2, element(Role::List, &[]))], Room::default()).unwrap();
        let mut again = vec![node(2, element(Role::List, &ids))];
        again.extend(ids.iter().map(|&i| node(i, element(Role::ListItem, &[]))));
        received += again.len() + ids.len() + 1;
        t.apply(again, Room::default()).unwrap();
    }
    assert!(t.work() - before <= 3 * received as u64, "{} para {received}", t.work() - before);
    check(&t);
}
