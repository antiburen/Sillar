#![forbid(unsafe_code)]

mod common;

use common::{document, element, node};
use sillar_a11y::{Content, DocKey, FlatText, NodeData, NodeId, NodeRef, Rect, Role, Segmentation, States, TabTree, TextLine, TextRun, Unit};
use sillar_text::unicode::segment::{grapheme_boundaries, word_boundaries};

const DOC: DocKey = DocKey(1);
const SEG: Segmentation = Segmentation { graphemes: grapheme_boundaries, words: word_boundaries };

fn at(node: u32) -> NodeRef {
    NodeRef { doc: DOC, node: NodeId(node) }
}

fn run(text: &str, breaks: &[(u32, u32, bool)]) -> NodeData {
    let lines = breaks.iter().map(|&(start, end, new_line)| TextLine { start, end, new_line, rect: Rect::default() }).collect();
    let mut n = NodeData::text(text);
    n.content = Content::Text(TextRun { text: text.into(), lines });
    n
}

fn flat(nodes: Vec<(u32, NodeData)>) -> FlatText {
    let mut tab = TabTree::new();
    tab.add_document(DOC);
    tab.set_main(DOC);
    tab.apply(DOC, nodes.into_iter().map(|(i, d)| node(i, d)), 0).unwrap();
    FlatText::new(&tab, tab.main_root().unwrap(), SEG)
}

/// Todas las unidades, andando hacia delante.
fn walk(t: &FlatText, unit: Unit) -> Vec<&str> {
    let mut out = Vec::new();
    let mut from = (!t.text().is_empty()).then_some(0);
    while let Some(start) = from {
        out.push(&t.text()[t.unit_at(unit, start)]);
        from = t.next_start(unit, start);
    }
    // Hacia atras salen las mismas.
    let mut back = Vec::new();
    let mut end = t.text().len();
    while let Some(start) = t.prev_start(unit, end) {
        back.push(&t.text()[t.unit_at(unit, start)]);
        end = start;
    }
    back.reverse();
    assert_eq!(back, out, "{unit:?}");
    assert_eq!(out.concat(), t.text());
    out
}

fn page() -> FlatText {
    flat(vec![
        (1, document(&[2, 4, 7, 9, 10])),
        (2, element(Role::Heading, &[3]).state(States::BLOCK)),
        (3, run("Título", &[(0, 7, true)])),
        (4, element(Role::Paragraph, &[5, 6]).state(States::BLOCK)),
        // "Hola, " y "mundo" en la misma linea; el texto de dentro se parte en otra.
        (5, run("Hola, ", &[(0, 6, true)])),
        (6, run("mundo grande", &[(0, 6, false), (6, 12, true)])),
        (7, element(Role::Paragraph, &[8]).state(States::BLOCK)),
        (8, element(Role::Img, &[]).name("gato")),
        (9, NodeData::secret(Role::PasswordInput, 2)),
        (10, element(Role::TextBox, &[]).value("año e\u{301}").state(States::BLOCK)),
    ])
}

#[test]
fn text_by_paragraph_line_word_and_character() {
    let t = page();
    assert_eq!(t.text(), "Título\nHola, mundo grande\n\u{FFFC}\n\u{2022}\u{2022}\naño e\u{301}");
    assert_eq!(walk(&t, Unit::Paragraph), ["Título\n", "Hola, mundo grande\n", "\u{FFFC}\n", "\u{2022}\u{2022}\n", "año e\u{301}"]);
    assert_eq!(walk(&t, Unit::Line), ["Título\n", "Hola, mundo ", "grande\n", "\u{FFFC}\n", "\u{2022}\u{2022}\n", "año e\u{301}"]);
    assert_eq!(walk(&t, Unit::Word), ["Título\n", "Hola", ", ", "mundo ", "grande\n", "\u{FFFC}\n", "\u{2022}", "\u{2022}\n", "año ", "e\u{301}"]);
    let chars = walk(&t, Unit::Character);
    assert_eq!(chars.last(), Some(&"e\u{301}"));
    assert_eq!(chars.len(), t.text().chars().count() - 1);
    assert_eq!(walk(&t, Unit::Document), [t.text()]);
}

#[test]
fn offsets_go_back_to_their_nodes() {
    let t = page();
    let text = t.text();
    let mundo = text.find("mundo").unwrap();
    assert_eq!(t.position(mundo + 2), Some((at(6), 2)));
    assert_eq!(t.offset_of(at(6), 2), Some(mundo + 2));
    assert_eq!(t.position(text.find('\u{FFFC}').unwrap()), Some((at(8), 0)));
    let secret = text.find('\u{2022}').unwrap();
    assert_eq!(t.position(secret + 3), Some((at(9), 1)));
    assert_eq!(t.offset_of(at(9), 2), Some(secret + 6));
    assert_eq!(t.offset_of(at(9), 3), None);
    // Los saltos entre bloques no son de nadie.
    assert_eq!(t.position(text.find('\n').unwrap()), None);
    assert_eq!(t.position(text.len()), Some((at(10), 8)));
    assert_eq!(t.offset_of(at(2), 0), None);
}

#[test]
fn empty_and_preformatted() {
    let t = flat(vec![(1, document(&[2])), (2, element(Role::Paragraph, &[]).state(States::BLOCK))]);
    assert_eq!((t.text(), t.unit_at(Unit::Word, 0), t.next_start(Unit::Line, 0)), ("", 0..0, None));
    let t = flat(vec![(1, document(&[2])), (2, run("a\n\nb\n", &[]))]);
    assert_eq!(walk(&t, Unit::Paragraph), ["a\n", "\n", "b\n"]);
    assert_eq!(walk(&t, Unit::Word), ["a\n", "\n", "b\n"]);
}

#[test]
fn a_huge_paragraph_is_cut_the_same_from_anywhere() {
    let long = "palabra ".repeat(3000);
    let solid = "x".repeat(20_000);
    let t = flat(vec![(1, document(&[2, 3])), (2, run(&long, &[])), (3, run(&solid, &[]))]);
    let words = walk(&t, Unit::Word);
    assert_eq!(words.iter().filter(|w| **w == "palabra ").count(), 3000);
    for offset in (0..t.text().len()).step_by(977) {
        let u = t.unit_at(Unit::Word, offset);
        assert!(u.contains(&offset), "{offset}: {u:?}");
        assert_eq!(t.unit_at(Unit::Word, u.start), u);
        assert!(t.unit_at(Unit::Character, offset).len() == 1);
    }
    // Un tramo sin blancos se corta, pero no se pierde.
    assert!(walk(&t, Unit::Word).len() > 3000);
}

/// Sin blancos y con caracteres de varios bytes, un corte cae en mitad de uno: toda posicion sigue
/// estando dentro de su unidad.
#[test]
fn every_offset_is_inside_its_unit_across_cuts() {
    let t = flat(vec![(1, document(&[2])), (2, run(&"字".repeat(6000), &[]))]);
    for offset in 0..t.text().len() {
        if !t.text().is_char_boundary(offset) {
            continue;
        }
        let u = t.unit_at(Unit::Character, offset);
        assert!(u.contains(&offset), "{offset}: {u:?}");
        assert_eq!(u.len(), 3, "{offset}");
    }
    assert_eq!(walk(&t, Unit::Character).len(), 6000);
}
