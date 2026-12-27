//! Entradas al azar, siempre las mismas (semilla fija).

#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;

use common::{check, element, node};
use sillar_a11y::{
    Change, Content, DocKey, DocTree, DumpOptions, FlatText, NodeData, NodeId, Position, Role, Room, Segmentation, Selection, States, TabTree, Unit, encode,
};
use sillar_text::unicode::segment::{grapheme_boundaries, word_boundaries};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// El arbol de un renderer correcto: cada nodo con sus datos y sus hijos.
#[derive(Clone, Default)]
struct Model(BTreeMap<u32, (NodeData, Vec<u32>)>);

impl Model {
    fn new() -> Model {
        Model(BTreeMap::from([(1, (NodeData::new(Role::Document), Vec::new()))]))
    }

    fn parents(&self) -> BTreeMap<u32, u32> {
        self.0.iter().flat_map(|(&id, (_, c))| c.iter().map(move |&c| (c, id))).collect()
    }

    fn depth(&self, parents: &BTreeMap<u32, u32>, mut id: u32) -> usize {
        let mut d = 0;
        while let Some(&p) = parents.get(&id) {
            (id, d) = (p, d + 1);
        }
        d
    }

    fn height(&self, id: u32) -> usize {
        self.0[&id].1.iter().map(|&c| 1 + self.height(c)).max().unwrap_or(0)
    }

    fn pick(&self, r: &mut Random) -> u32 {
        *self.0.keys().nth(r.below(self.0.len())).unwrap()
    }

    /// Los que pueden tener hijos.
    fn holds(&self, id: u32) -> bool {
        matches!(self.0[&id].0.content, Content::Element { .. })
    }

    fn mutate(&mut self, r: &mut Random, next: &mut u32) {
        let parents = self.parents();
        let id = self.pick(r);
        match r.below(12) {
            0..=6 if self.holds(id) && self.depth(&parents, id) < 20 && self.0.len() < 300 => {
                let data = match r.below(4) {
                    0 => NodeData::text(&"palabra año ".repeat(r.below(3))),
                    1 => NodeData::secret(Role::TextBox, r.below(9) as u32),
                    2 => NodeData::new(Role::Paragraph).state(States::BLOCK),
                    _ => NodeData::new(Role::Group),
                };
                let at = r.below(self.0[&id].1.len() + 1);
                self.0.get_mut(&id).unwrap().1.insert(at, *next);
                self.0.insert(*next, (data, Vec::new()));
                *next += 1;
            }
            7 if id != 1 => {
                self.0.get_mut(&parents[&id]).unwrap().1.retain(|&c| c != id);
                let mut stack = vec![id];
                while let Some(n) = stack.pop() {
                    stack.extend(self.0.remove(&n).unwrap().1);
                }
            }
            8 | 9 if id != 1 => {
                // Mover un subarbol bajo otro que no este dentro de el.
                let to = self.pick(r);
                let inside = std::iter::successors(Some(to), |a| parents.get(a).copied()).any(|a| a == id);
                if !inside && self.holds(to) && self.depth(&parents, to) + self.height(id) <= 40 {
                    self.0.get_mut(&parents[&id]).unwrap().1.retain(|&c| c != id);
                    let at = r.below(self.0[&to].1.len() + 1);
                    self.0.get_mut(&to).unwrap().1.insert(at, id);
                }
            }
            10 => self.0.get_mut(&id).unwrap().1.reverse(),
            _ if id != 1 && self.holds(id) => {
                let data = &mut self.0.get_mut(&id).unwrap().0;
                *data = NodeData::new(Role::Group).name(&format!("n{}", r.below(1000)));
            }
            _ => {}
        }
    }

    fn full(&self, id: u32) -> NodeData {
        let (data, children) = &self.0[&id];
        data.clone().children(children)
    }

    /// Lo que manda un renderer correcto para pasar de `old` a `self`.
    fn changes(&self, old: &Model) -> Vec<Change> {
        let (parents, before) = (self.parents(), old.parents());
        let mut out = Vec::new();
        let mut stack = vec![(1, false)];
        while let Some((id, parent_fresh)) = stack.pop() {
            let was = old.0.get(&id);
            // Lo nuevo, lo que cambia de padre y todo lo que cuelga de eso va entero.
            let fresh = parent_fresh || was.is_none() || parents.get(&id) != before.get(&id);
            let (data, children) = &self.0[&id];
            let relisted = was.is_none_or(|(_, c)| c != children);
            if fresh || relisted || was.is_some_and(|(d, _)| d != data) {
                let mut full = self.full(id);
                if let Content::Element { children, .. } = &mut full.content
                    && !fresh
                    && !relisted
                {
                    *children = None;
                }
                out.push(node(id, full));
            }
            stack.extend(children.iter().map(|&c| (c, fresh)));
        }
        out
    }

    fn compare(&self, t: &DocTree) {
        assert_eq!(t.len(), self.0.len());
        for (&id, (data, children)) in &self.0 {
            let n = t.node(NodeId(id)).unwrap();
            assert_eq!(n.children(), children.iter().map(|&c| NodeId(c)).collect::<Vec<_>>(), "{id}");
            let mut expected = data.clone();
            if let Content::Element { children, .. } = &mut expected.content {
                *children = None;
            }
            assert_eq!(n.data(), &expected, "{id}");
        }
    }
}

#[test]
fn a_correct_renderer_is_followed_exactly() {
    // Que de verdad crece, quita y mueve.
    let (mut biggest, mut removed, mut moved) = (0, 0, 0);
    for seed in 1..=40u64 {
        let mut r = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut next = 2;
        let mut sent = Model::new();
        let mut t = DocTree::new();
        t.apply(sent.changes(&Model::default()), Room::default()).unwrap();
        for _ in 0..150 {
            let mut model = sent.clone();
            for _ in 0..=r.below(8) {
                model.mutate(&mut r, &mut next);
            }
            let mut changes = model.changes(&sent);
            // El orden dentro de un envio da igual.
            for i in (1..changes.len()).rev() {
                changes.swap(i, r.below(i + 1));
            }
            let messages = encode(&changes).unwrap();
            for m in &messages {
                let done = t.receive(m, Room::default()).unwrap_or_else(|e| panic!("semilla {seed}: {e}"));
                if let Some(c) = done {
                    removed += c.removed.len();
                    moved += c.added.iter().filter(|i| c.removed.contains(i)).count();
                }
            }
            biggest = biggest.max(t.len());
            check(&t);
            model.compare(&t);
            sent = model;
        }
    }
    assert!(biggest > 100 && removed > 1000 && moved > 500, "{biggest} {removed} {moved}");
}

fn garble(r: &mut Random, m: &mut Vec<u8>) {
    for _ in 0..=r.below(4) {
        if m.len() < 3 {
            break;
        }
        let i = 2 + r.below(m.len() - 2);
        match r.below(5) {
            0 => m.truncate(i),
            1 => m[i] = r.next() as u8,
            2 => m.insert(i, r.next() as u8),
            3 => {
                let n = (1 + r.below(30)).min(m.len() - i);
                let piece = m[i..i + n].to_vec();
                m.splice(i..i, piece);
            }
            _ => m[i] ^= 1 << r.below(8),
        }
    }
}

#[test]
fn garbled_messages_never_break_the_tree() {
    let mut r = Random(0x5EED_CAFE_F00D_0001);
    let (mut accepted, mut refused) = (0, 0);
    let seg = Segmentation { graphemes: grapheme_boundaries, words: word_boundaries };
    for _ in 0..400 {
        let mut next = 2;
        let mut sent = Model::new();
        let mut tab = TabTree::new();
        tab.add_document(DocKey(1));
        tab.set_main(DocKey(1));
        tab.apply(DocKey(1), sent.changes(&Model::default()), 0).unwrap();
        for _ in 0..40 {
            let mut model = sent.clone();
            for _ in 0..=r.below(20) {
                model.mutate(&mut r, &mut next);
            }
            let mut changes = model.changes(&sent);
            let any = |r: &mut Random| NodeId(1 + r.below(next as usize + 2) as u32);
            if r.below(8) == 0 {
                changes.push(Change::Focus(Some(any(&mut r))));
                let at = |r: &mut Random| Position { node: any(r), offset: r.below(4) as u32 };
                changes.push(Change::Selection(Some(Selection { anchor: at(&mut r), focus: at(&mut r) })));
                changes.push(Change::Scroll { node: any(&mut r), x: r.below(100) as f32, y: 0.0 });
            }
            if r.below(12) == 0 {
                changes.push(node(1 + r.below(next as usize) as u32, element(Role::Group, &[1 + r.below(next as usize) as u32])));
            }
            let mut message = encode(&changes).unwrap().concat();
            if r.below(8) == 0 {
                garble(&mut r, &mut message);
            }
            let result = tab.receive(DocKey(1), &message, 0);
            let doc = tab.document(DocKey(1)).unwrap();
            match result {
                Ok(_) => accepted += 1,
                Err(_) => {
                    assert!(doc.is_empty());
                    refused += 1;
                }
            }
            // Lo aceptado sigue siendo un arbol que se puede recorrer entero.
            if result != Ok(None) {
                check(doc);
            }
            assert_eq!((tab.len(), tab.bytes()), (doc.len(), doc.bytes()));
            if let Some(root) = tab.main_root() {
                let flat = FlatText::new(&tab, root, seg);
                let at = r.below(flat.text().len() + 2);
                for unit in [Unit::Character, Unit::Word, Unit::Line, Unit::Paragraph] {
                    let range = flat.unit_at(unit, at);
                    assert!(flat.text().get(range).is_some());
                    flat.prev_start(unit, at);
                }
                assert!(!tab.dump(root, DumpOptions { ids: true, rects: true }).is_empty());
            }
            // Si se ha roto, el renderer se mata: empieza otro.
            if !matches!(result, Ok(Some(_))) {
                break;
            }
            sent = model;
            // Lo que un cambio extra o la basura hayan alterado ya no es el del modelo.
            let doc = tab.document(DocKey(1)).unwrap();
            if doc.len() != sent.0.len() || sent.0.keys().any(|&i| doc.node(NodeId(i)).is_none_or(|n| n.children().len() != sent.0[&i].1.len())) {
                break;
            }
        }
    }
    assert!(accepted > 1000 && refused > 200, "{accepted} aceptados, {refused} rechazados");
    // Bytes del todo al azar.
    let mut t = DocTree::new();
    for _ in 0..20_000 {
        let mut m = vec![1, 0];
        m.extend((0..r.below(80)).map(|_| if r.below(3) == 0 { r.next() as u8 } else { r.below(8) as u8 }));
        if t.receive(&m, Room::default()).is_ok() {
            check(&t);
        }
    }
}
