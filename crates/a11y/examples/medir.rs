//! Tiempo y memoria del arbol con paginas sinteticas de 5 000 y 50 000 nodos:
//! `cargo run --release -p sillar-a11y --example medir`.
#![forbid(unsafe_code)]

use std::hint::black_box;
use std::time::{Duration, Instant};

use sillar_a11y::{
    Change, Content, DocKey, DocTree, DumpOptions, FlatText, IntKey, NodeData, NodeId, Rect, Role, Room, Segmentation, States, StrKey, TabTree, TextLine,
    TextRun, Unit, encode,
};
use sillar_sys::process::current_memory_usage;
use sillar_text::unicode::segment::{grapheme_boundaries, word_boundaries};

const SENTENCE: &str = "Un parrafo cualquiera de una pagina, con sus palabras. ";

fn text(y: f32) -> NodeData {
    let mut n = NodeData::text(SENTENCE).at(Rect::new(8.0, y, 600.0, 18.0));
    let line = TextLine { start: 0, end: SENTENCE.len() as u32, new_line: true, rect: n.rect };
    n.content = Content::Text(TextRun { text: SENTENCE.into(), lines: [line].into() });
    n
}

/// Secciones de encabezado, parrafos con un enlace, una lista y un boton, hasta `size` nodos.
fn page(size: u32) -> Vec<Change> {
    let mut out = Vec::new();
    let mut sections = Vec::new();
    let mut next = 2u32;
    let mut add = |data: NodeData, out: &mut Vec<Change>| {
        out.push(Change::Node(NodeId(next), data));
        next += 1;
        next - 1
    };
    let mut y = 0.0;
    let mut used = 1;
    while used < size {
        let mut children = Vec::new();
        let title = add(text(y), &mut out);
        children.push(add(NodeData::new(Role::Heading).int(IntKey::Level, 2).name("Apartado").state(States::BLOCK).children(&[title]), &mut out));
        for _ in 0..4 {
            y += 40.0;
            let (a, inside) = (add(text(y), &mut out), add(text(y), &mut out));
            let link = NodeData::new(Role::Link).name("enlace a otra parte").str(StrKey::Url, "https://ejemplo.invalid/una/ruta").state(States::FOCUSABLE);
            let link = add(link.children(&[inside]), &mut out);
            let b = add(text(y), &mut out);
            children.push(add(NodeData::new(Role::Paragraph).state(States::BLOCK).at(Rect::new(8.0, y, 600.0, 36.0)).children(&[a, link, b]), &mut out));
        }
        let items: Vec<u32> = (0..5)
            .map(|_| {
                let t = add(text(y), &mut out);
                add(NodeData::new(Role::ListItem).state(States::BLOCK).children(&[t]), &mut out)
            })
            .collect();
        children.push(add(NodeData::new(Role::List).int(IntKey::SetSize, 5).children(&items), &mut out));
        children.push(add(NodeData::new(Role::Button).name("Enviar").state(States::FOCUSABLE | States::CLICKABLE), &mut out));
        used += 2 + 4 * 5 + 11 + 1;
        sections.push(add(NodeData::new(Role::Region).name("Apartado").children(&children), &mut out));
        used += 1;
    }
    out.insert(0, Change::Node(NodeId::ROOT, NodeData::new(Role::Document).name("Pagina").state(States::SCROLLS).children(&sections)));
    out
}

fn best(times: u32, mut f: impl FnMut()) -> Duration {
    (0..times)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed()
        })
        .min()
        .unwrap_or_default()
}

fn receive(messages: &[Vec<u8>]) -> DocTree {
    let mut t = DocTree::new();
    for m in messages {
        t.receive(m, Room::default()).unwrap();
    }
    t
}

fn private() -> i64 {
    current_memory_usage().map_or(0, |m| m.private_bytes as i64)
}

fn main() {
    let seg = Segmentation { graphemes: grapheme_boundaries, words: word_boundaries };
    for (size, copies, reps) in [(5_000, 40, 100), (50_000, 6, 30)] {
        let changes = page(size);
        let messages = encode(&changes).unwrap();
        let wire: usize = messages.iter().map(Vec::len).sum();
        let tree = receive(&messages);
        println!("== {} nodos: {} KB en {} mensajes", tree.len(), wire / 1024, messages.len());

        // Memoria privada de varias copias, para que el ruido del reparto pese poco.
        let before = private();
        let kept: Vec<DocTree> = (0..copies).map(|_| receive(&messages)).collect();
        let each = (private() - before) / i64::from(copies);
        println!("memoria: {} KB por arbol (privada); {} KB segun el recuento del tope", each / 1024, tree.bytes() / 1024);
        drop(kept);

        println!("codificar: {:?}", best(reps, || drop(black_box(encode(&changes).unwrap()))));
        let mut done = Vec::new();
        println!("primer arbol (leer, validar y montar): {:?}", best(reps, || done.push(receive(&messages))));
        println!("soltarlo: {:?}", best(reps, || drop(done.pop())));

        // Un cambio pequeno: un texto y el nombre de un enlace.
        let small: Vec<Change> = changes.iter().filter(|c| matches!(c, Change::Node(_, n) if matches!(n.content, Content::Text(_)))).take(2).cloned().collect();
        let small = encode(&small).unwrap();
        let mut tree = tree;
        println!("cambio de dos textos ({} bytes): {:?}", small[0].len(), best(10_000, || drop(tree.receive(&small[0], Room::default()).unwrap())));

        let mut tab = TabTree::new();
        tab.add_document(DocKey(1));
        tab.set_main(DocKey(1));
        for m in &messages {
            tab.receive(DocKey(1), m, 0).unwrap();
        }
        let root = tab.main_root().unwrap();
        println!("texto aplanado: {:?}", best(reps, || drop(black_box(FlatText::new(&tab, root, seg)))));
        let flat = FlatText::new(&tab, root, seg);
        let middle = flat.text().len() / 2;
        println!(
            "palabra en la mitad ({} KB de texto): {:?}",
            flat.text().len() / 1024,
            best(10_000, || {
                black_box(flat.unit_at(Unit::Word, black_box(middle)));
            })
        );
        println!("foto para otros hilos: {:?}", best(reps, || drop(black_box(tab.snapshot()))));
        let shot = tab.snapshot();
        println!(
            "punteria (fallando en todo): {:?}",
            best(reps, || {
                black_box(shot.hit_test(-1.0, -1.0));
            })
        );
        println!("volcado: {:?}", best(reps, || drop(black_box(tab.dump(root, DumpOptions::default())))));
    }
}
