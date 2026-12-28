#![forbid(unsafe_code)]

mod common;

use common::{check, document, element, node, tree};
use sillar_a11y::{
    Announcement, Change, Content, DocKey, DocTree, DumpOptions, HasPopup, IntKey, NodeData, NodeId, NodeRef, Politeness, Position, Prop, Range, Rect,
    Relation, Role, Room, Selection, States, StrKey, TabTree, TextLine, TextRun, decode, encode,
};

fn line(start: u32, end: u32, new_line: bool, y: f32) -> TextLine {
    TextLine { start, end, new_line, rect: Rect::new(0.0, y, 100.0, 16.0) }
}

fn every_kind_of_change() -> Vec<Change> {
    let states = (States::FOCUSABLE | States::BLOCK | States::VERTICAL).with_has_popup(HasPopup::Dialog);
    let mut full = NodeData::new(Role::Slider)
        .name("Volumen")
        .str(StrKey::Description, "de 0 a 10")
        .int(IntKey::Level, 300)
        .related(Relation::LabelledBy, &[NodeId(7), NodeId(u32::MAX)])
        .related(Relation::ActiveDescendant, &[])
        .state(states)
        .at(Rect::new(-1.5, 2.0, 3.0, 4.0))
        .children(&[9, 300_000]);
    full.content = Content::Element {
        value: Some("siete".into()),
        range: Some(Box::new(Range { now: Some(7.5), min: None, max: Some(10.0), step: Some(0.5) })),
        children: Some(vec![NodeId(9), NodeId(300_000)]),
    };
    let mut kept = NodeData::new(Role::Group);
    kept.content = Content::Element { value: None, range: None, children: None };
    let mut text = NodeData::text("añ\nb");
    text.content = Content::Text(TextRun { text: "añ\nb".into(), lines: [line(0, 4, true, 0.0), line(4, 5, true, 16.0)].into() });
    let at = Position { node: NodeId(4), offset: 1 };
    vec![
        node(2, full),
        node(3, kept),
        node(4, text),
        node(5, NodeData::secret(Role::PasswordInput, 8)),
        Change::Focus(Some(NodeId(5))),
        Change::Focus(None),
        Change::Selection(Some(Selection { anchor: at, focus: at })),
        Change::Selection(None),
        Change::Scroll { node: NodeId(2), x: 1.0, y: -2.0 },
        Change::Announce(Announcement { text: "Guardado".into(), politeness: Politeness::Assertive }),
    ]
}

#[test]
fn encoding_round_trips() {
    let changes = every_kind_of_change();
    let messages = encode(&changes).unwrap();
    assert_eq!(messages.len(), 1);
    let message = decode(&messages[0]).unwrap();
    assert!(!message.more);
    let back: Vec<Change> = message.map(Result::unwrap).collect();
    assert_eq!(back, changes);
}

/// Un formulario pequeno: encabezado, parrafo en dos lineas, campo, contrasena y boton.
fn form() -> Vec<Change> {
    let mut heading = element(Role::Heading, &[5]).int(IntKey::Level, 1).state(States::BLOCK);
    heading.rect = Rect::new(0.0, 0.0, 200.0, 20.0);
    let mut wrapped = NodeData::text("uno dos tres cuatro");
    wrapped.content = Content::Text(TextRun { text: "uno dos tres cuatro".into(), lines: [line(0, 8, true, 40.0), line(8, 19, true, 56.0)].into() });
    vec![
        node(1, document(&[2, 3, 4, 8, 9]).name("Alta").state(States::SCROLLS).at(Rect::new(0.0, 0.0, 800.0, 600.0))),
        node(2, heading),
        node(3, element(Role::Paragraph, &[6, 7]).state(States::BLOCK)),
        node(4, element(Role::TextBox, &[]).name("Usuario").value("ana").state(States::FOCUSABLE | States::BLOCK)),
        node(5, NodeData::text("Alta de cuenta")),
        node(6, wrapped),
        node(7, element(Role::Img, &[]).name("gato")),
        node(8, NodeData::secret(Role::PasswordInput, 3).name("Contraseña").state(States::FOCUSABLE)),
        node(9, element(Role::Button, &[10]).state(States::FOCUSABLE | States::BLOCK).at(Rect::new(10.0, 500.0, 80.0, 30.0))),
        node(10, NodeData::text("Enviar")),
        Change::Focus(Some(NodeId(4))),
    ]
}

#[test]
fn the_dump_is_the_tree() {
    let t = tree(form());
    check(&t);
    assert_eq!(
        t.dump(DumpOptions::default()),
        r#"document "Alta" scrolls
  heading level=1 block
    text "Alta de cuenta"
  paragraph block
    text "uno dos tres cuatro"
    img "gato"
  textbox "Usuario" focusable block value="ana" focused
  html-input-password "Contraseña" focusable secret(3)
  button focusable block
    text "Enviar"
"#
    );
    let ids = t.dump(DumpOptions { ids: true, rects: true });
    assert!(ids.contains("  #9 button focusable block [10,500 80x30]\n"), "{ids}");
}

#[test]
fn a_child_left_out_of_the_list_goes_with_everything_under_it() {
    let mut t = tree(form());
    let changes = t.apply([node(1, document(&[2, 4, 8, 9]))], Room::default()).unwrap();
    check(&t);
    let mut removed = changes.removed;
    removed.sort();
    assert_eq!(removed, [NodeId(3), NodeId(6), NodeId(7)]);
    assert_eq!(changes.updated, [NodeId(1)]);
    assert!(changes.added.is_empty() && !changes.focus);
}

#[test]
fn a_node_that_keeps_its_children_does_not_list_them() {
    let mut t = tree(form());
    let mut renamed = NodeData::new(Role::Document).name("Otra");
    renamed.content = Content::Element { value: None, range: None, children: None };
    let changes = t.apply([node(1, renamed)], Room::default()).unwrap();
    check(&t);
    assert_eq!(changes.updated, [NodeId(1)]);
    assert_eq!(t.root().unwrap().children().len(), 5);
    assert_eq!(t.root().unwrap().data().get_str(StrKey::Name), Some("Otra"));
}

#[test]
fn a_moved_node_comes_whole() {
    let mut t = tree(form());
    // La imagen pasa del parrafo al boton.
    let changes = t
        .apply(
            [node(3, element(Role::Paragraph, &[6])), node(9, element(Role::Button, &[7, 10])), node(7, element(Role::Img, &[]).name("gato"))],
            Room::default(),
        )
        .unwrap();
    check(&t);
    assert_eq!(changes.added, [NodeId(7)]);
    assert_eq!(changes.removed, [NodeId(7)]);
    assert_eq!(t.node(NodeId(7)).unwrap().parent(), Some(NodeId(9)));
}

#[test]
fn a_new_order_keeps_the_nodes() {
    let mut t = tree(form());
    let changes = t.apply([node(1, document(&[9, 8, 4, 3, 2]))], Room::default()).unwrap();
    check(&t);
    assert!(changes.added.is_empty() && changes.removed.is_empty());
    assert_eq!(t.node(NodeId(9)).unwrap().index_in_parent(), 0);
}

#[test]
fn focus_and_selection_follow_the_tree() {
    let mut t = tree(form());
    let at = |node, offset| Position { node: NodeId(node), offset };
    let selection = Selection { anchor: at(6, 0), focus: at(8, 3) };
    let changes = t.apply([Change::Selection(Some(selection))], Room::default()).unwrap();
    assert!(changes.selection && t.selection() == Some(selection));
    // Se va el parrafo: la seleccion ya no apunta a nada.
    let changes = t.apply([node(1, document(&[2, 4, 8, 9]))], Room::default()).unwrap();
    assert!(changes.selection && t.selection().is_none() && !changes.focus);
    let changes = t.apply([node(1, document(&[2, 8, 9]))], Room::default()).unwrap();
    assert!(changes.focus && t.focus().is_none());
    check(&t);
}

#[test]
fn nothing_shows_until_the_last_message() {
    // Mas de un mensaje: nombres grandes.
    let ids: Vec<u32> = (2..62).collect();
    let mut changes = vec![node(1, document(&ids))];
    changes.extend(ids.iter().map(|&i| node(i, element(Role::Button, &[]).name(&"x".repeat(60_000)))));
    let messages = encode(&changes).unwrap();
    assert!(messages.len() >= 4 && messages.iter().all(|m| m.len() <= sillar_a11y::limits::MAX_MESSAGE));
    let mut t = DocTree::new();
    for m in &messages[..messages.len() - 1] {
        assert_eq!(t.receive(m, Room::default()), Ok(None));
        assert!(t.is_empty() && t.bytes() > 0);
    }
    let done = t.receive(messages.last().unwrap(), Room::default()).unwrap().unwrap();
    assert_eq!(done.added.len(), 61);
    check(&t);
}

#[test]
fn a_secret_has_nowhere_to_put_its_value() {
    let secret = NodeData::secret(Role::TextBox, 7).value("hunter2").children(&[2]);
    assert_eq!(secret.content, Content::Secret { chars: 7 });
    let changes = [node(1, document(&[2])), node(2, secret)];
    let bytes = encode(&changes).unwrap().concat();
    assert!(!bytes.windows(7).any(|w| w == b"hunter2"));
    let t = tree(changes.to_vec());
    assert!(t.dump(DumpOptions::default()).contains("textbox secret(7)"));
    // El rol de campo de contrasena no admite otra cosa que un secreto.
    for leaky in [element(Role::PasswordInput, &[]).value("hunter2"), element(Role::PasswordInput, &[3]), element(Role::PasswordInput, &[])] {
        let mut t = DocTree::new();
        let r = t.apply([node(1, document(&[2])), node(2, leaky)], Room::default());
        assert_eq!(r, Err(sillar_a11y::Error::Malformed));
    }
}

#[test]
fn relations_to_missing_nodes_are_ignored() {
    let t = tree(vec![
        node(1, document(&[2, 3])),
        node(2, element(Role::Group, &[]).related(Relation::Controls, &[NodeId(99), NodeId(3)])),
        node(3, element(Role::Group, &[])),
    ]);
    assert_eq!(t.related(NodeId(2), Relation::Controls).collect::<Vec<_>>(), [NodeId(3)]);
    assert_eq!(t.node(NodeId(2)).unwrap().data().get_related(Relation::Controls).len(), 2);
    assert_eq!(t.node(NodeId(2)).unwrap().data().props, [Prop::Related(Relation::Controls, [NodeId(99), NodeId(3)].into())]);
}

const MAIN: DocKey = DocKey(1);
const CHILD: DocKey = DocKey(2);

fn at(doc: DocKey, node: u32) -> NodeRef {
    NodeRef { doc, node: NodeId(node) }
}

/// Un documento con un marco desplazado dentro de una zona desplazada.
fn framed() -> TabTree {
    let mut tab = TabTree::new();
    assert!(tab.add_document(MAIN) && tab.add_document(CHILD) && !tab.add_document(MAIN));
    tab.set_main(MAIN);
    let main = [
        node(1, document(&[2, 5]).state(States::SCROLLS).at(Rect::new(0.0, 0.0, 800.0, 600.0))),
        node(2, element(Role::Group, &[3, 4]).state(States::SCROLLS).at(Rect::new(10.0, 100.0, 400.0, 300.0))),
        node(3, element(Role::Iframe, &[]).at(Rect::new(20.0, 30.0, 200.0, 100.0))),
        node(4, element(Role::Button, &[]).at(Rect::new(0.0, 200.0, 50.0, 20.0))),
        node(5, element(Role::Button, &[]).state(States::FIXED).at(Rect::new(700.0, 0.0, 50.0, 20.0))),
        Change::Scroll { node: NodeId(1), x: 0.0, y: 40.0 },
        Change::Scroll { node: NodeId(2), x: 5.0, y: 0.0 },
        Change::Focus(Some(NodeId(3))),
    ];
    let child = [
        node(1, document(&[2]).state(States::SCROLLS).at(Rect::new(0.0, 0.0, 196.0, 96.0))),
        node(2, element(Role::Link, &[]).name("dentro").at(Rect::new(1.0, 1.0, 10.0, 10.0))),
    ];
    tab.apply(MAIN, main, 0).unwrap();
    tab.apply(CHILD, child, 0).unwrap();
    assert!(tab.attach(at(MAIN, 3), CHILD, (2.0, 2.0)));
    tab
}

#[test]
fn frames_are_stitched_by_the_caller() {
    let mut tab = framed();
    assert_eq!(tab.len(), 7);
    let host = at(MAIN, 3);
    let root = at(CHILD, 1);
    assert_eq!(tab.children(host).collect::<Vec<_>>(), [root]);
    assert_eq!(tab.parent(root), Some(host));
    assert_eq!((tab.next_sibling(root), tab.prev_sibling(root)), (None, None));
    assert_eq!(tab.next_sibling(host), Some(at(MAIN, 4)));
    assert_eq!(tab.prev_sibling(at(MAIN, 4)), Some(host));
    assert_eq!(tab.parent(at(MAIN, 1)), None);
    // El foco entra en el marco: su documento, y luego lo que diga.
    assert_eq!(tab.focus(), Some(root));
    tab.apply(CHILD, [Change::Focus(Some(NodeId(2)))], 0).unwrap();
    assert_eq!(tab.focus(), Some(at(CHILD, 2)));
    assert_eq!(
        tab.dump(tab.main_root().unwrap(), DumpOptions::default()),
        "document scrolls\n  group scrolls\n    html-iframe\n      document scrolls\n        link \"dentro\" focused\n    button\n  button fixed\n"
    );
    // Los marcos no pueden formar un ciclo ni compartirse.
    assert!(!tab.attach(at(CHILD, 2), MAIN, (0.0, 0.0)));
    assert!(!tab.attach(at(MAIN, 4), CHILD, (0.0, 0.0)));
    tab.add_document(DocKey(3));
    assert!(!tab.attach(host, DocKey(3), (0.0, 0.0)));
    assert!(tab.attach(at(CHILD, 2), DocKey(3), (0.0, 0.0)));
    tab.detach(CHILD);
    assert!(tab.parent(root).is_none() && tab.child_count(host) == 0);
    assert!(!tab.attach(at(DocKey(3), 1), DocKey(3), (0.0, 0.0)));
}

#[test]
fn rectangles_follow_scrolls_and_frames() {
    let tab = framed();
    // Marco: 20,30 en el grupo, que esta en 10,100 con 5 de desplazamiento; la pagina, 40.
    assert_eq!(tab.bounds(at(MAIN, 3)), Some(Rect::new(25.0, 90.0, 200.0, 100.0)));
    assert_eq!(tab.bounds(at(MAIN, 5)), Some(Rect::new(700.0, 0.0, 50.0, 20.0)));
    assert_eq!(tab.bounds(at(CHILD, 2)), Some(Rect::new(28.0, 93.0, 10.0, 10.0)));
    assert_eq!(tab.bounds(at(CHILD, 9)), None);
}

#[test]
fn a_frame_is_only_shown_under_a_frame_and_leaves_with_its_document() {
    let mut tab = framed();
    // El id del marco pasa a ser de otra cosa: no hereda el documento.
    tab.apply(MAIN, [node(3, element(Role::Button, &[]))], 0).unwrap();
    assert_eq!(tab.child_count(at(MAIN, 3)), 0);
    assert_eq!(tab.parent(at(CHILD, 1)), None);
    tab.remove_document(CHILD);
    assert_eq!(tab.len(), 5);
    assert!(tab.document(CHILD).is_none());
    tab.remove_document(MAIN);
    assert!(tab.is_empty() && tab.bytes() == 0 && tab.main_root().is_none() && tab.focus().is_none());
}

#[test]
fn announcements_have_a_rate() {
    let mut tab = TabTree::new();
    tab.add_document(MAIN);
    let say = || Change::Announce(Announcement { text: "hecho".into(), politeness: Politeness::Polite });
    let mut heard = |n: usize, now| tab.apply(MAIN, (0..n).map(|_| say()), now).unwrap().announcements.len();
    assert_eq!(heard(50, 1000), 10);
    assert_eq!(heard(50, 1000), 0);
    assert_eq!(heard(50, 1250), 2);
    assert_eq!(heard(1, 1300), 1);
    assert_eq!(heard(50, 60_000), 10);
}

#[test]
fn roles_keep_their_numbers_and_names() {
    let mut names = std::collections::HashSet::new();
    for (i, &role) in Role::ALL.iter().enumerate() {
        assert_eq!(Role::from_u8(i as u8), Some(role));
        assert!(names.insert(role.name()), "{}", role.name());
    }
    assert_eq!(Role::from_u8(Role::ALL.len() as u8), None);
    assert_eq!(Role::from_aria("Button"), Some(Role::Button));
    assert_eq!(Role::from_aria("presentation"), Some(Role::None));
    assert_eq!(Role::from_aria("image"), Some(Role::Img));
    for unknown in ["text", "widget", "html-video", "", "button "] {
        assert_eq!(Role::from_aria(unknown), None, "{unknown}");
    }
}

#[test]
fn clipping_keeps_whole_characters() {
    use sillar_a11y::limits::clip;
    assert_eq!((clip("año", 10), clip("año", 3), clip("año", 2), clip("año", 0)), ("año", "añ", "a", ""));
}
