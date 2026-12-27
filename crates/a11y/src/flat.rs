//! El texto de un subarbol seguido, para leerlo por caracter, palabra, linea y parrafo.
//!
//! Las lineas son las que dice el renderer en los trozos de cada texto; los parrafos, los nodos
//! [`States::BLOCK`] y los saltos del propio texto. Un objeto sin texto ocupa un caracter de
//! sustitucion (su nombre se pide con [`FlatText::position`]) y un secreto, un punto por caracter.
//! Las fronteras de grafema y de palabra (UAX 29) las pone quien llama.

use std::collections::HashMap;
use std::ops::Range;

use crate::node::BULLET;
use crate::{Content, NodeRef, States, TabTree};

/// Ventana en la que se buscan palabras y grafemas: un parrafo, o trozos de este tamano de los
/// enormes, para que cada consulta cueste poco.
const CHUNK: usize = 4096;

const OBJECT: char = '\u{FFFC}';

/// Las fronteras de UAX 29 de un texto como desplazamientos en bytes, con 0 y su longitud.
#[derive(Clone, Copy)]
pub struct Segmentation {
    pub graphemes: fn(&str) -> Vec<usize>,
    pub words: fn(&str) -> Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Character,
    Word,
    Line,
    Paragraph,
    Document,
}

struct Span {
    start: usize,
    len: usize,
    node: NodeRef,
    secret: bool,
}

pub struct FlatText {
    text: String,
    spans: Vec<Span>,
    by_node: HashMap<NodeRef, usize>,
    lines: Vec<usize>,
    paragraphs: Vec<usize>,
    segmentation: Segmentation,
}

enum Step {
    Enter(NodeRef),
    /// Se acaba un bloque.
    Break,
}

impl FlatText {
    pub fn new(tree: &TabTree, from: NodeRef, segmentation: Segmentation) -> FlatText {
        let mut flat = FlatText { text: String::new(), spans: Vec::new(), by_node: HashMap::new(), lines: vec![0], paragraphs: vec![0], segmentation };
        let mut pending_break = false;
        let mut stack = vec![Step::Enter(from)];
        while let Some(step) = stack.pop() {
            let Step::Enter(r) = step else {
                pending_break = true;
                continue;
            };
            let Some(node) = tree.node(r) else { continue };
            if node.states().contains(States::BLOCK) {
                pending_break = true;
                stack.push(Step::Break);
            }
            let leaf = tree.child_count(r) == 0;
            let piece = match &node.data().content {
                Content::Text(t) => !t.text.is_empty(),
                Content::Secret { chars } => *chars > 0,
                Content::Element { value, .. } => leaf && (value.as_ref().is_some_and(|v| !v.is_empty()) || node.role().is_object()),
            };
            if !piece {
                stack.extend(tree.children(r).rev().map(Step::Enter));
                continue;
            }
            // El salto se escribe solo si despues hay algo.
            if std::mem::take(&mut pending_break) && !flat.text.is_empty() {
                if !flat.text.ends_with('\n') {
                    flat.text.push('\n');
                }
                flat.start_paragraph(flat.text.len());
            }
            let start = flat.text.len();
            let mut secret = false;
            match &node.data().content {
                Content::Text(t) => {
                    flat.text.push_str(&t.text);
                    flat.lines.extend(t.lines.iter().filter(|l| l.new_line).map(|l| start + l.start as usize));
                    for (i, _) in t.text.match_indices('\n') {
                        flat.start_paragraph(start + i + 1);
                    }
                }
                Content::Secret { chars } => {
                    secret = true;
                    flat.text.extend((0..*chars).map(|_| BULLET));
                }
                Content::Element { value, .. } => match value.as_deref().filter(|v| !v.is_empty()) {
                    Some(v) => flat.text.push_str(v),
                    None => flat.text.push(OBJECT),
                },
            }
            flat.by_node.insert(r, flat.spans.len());
            flat.spans.push(Span { start, len: flat.text.len() - start, node: r, secret });
        }
        for starts in [&mut flat.lines, &mut flat.paragraphs] {
            starts.sort_unstable();
            starts.dedup();
            // Un salto al final no abre nada.
            while starts.len() > 1 && starts.last() == Some(&flat.text.len()) {
                starts.pop();
            }
        }
        flat
    }

    fn start_paragraph(&mut self, at: usize) {
        self.paragraphs.push(at);
        self.lines.push(at);
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// El nodo del que sale el byte `offset` y el sitio dentro de el: bytes, o caracteres si es un
    /// secreto. `None` en los saltos que se anaden entre bloques y fuera del texto.
    pub fn position(&self, offset: usize) -> Option<(NodeRef, u32)> {
        let i = self.spans.partition_point(|s| s.start <= offset).checked_sub(1)?;
        let s = &self.spans[i];
        let inside = offset - s.start;
        let inside = if offset < s.start + s.len {
            inside
        } else if offset == self.text.len() {
            s.len
        } else {
            return None;
        };
        Some((s.node, if s.secret { (inside / BULLET.len_utf8()) as u32 } else { inside as u32 }))
    }

    /// Lo contrario de [`FlatText::position`].
    pub fn offset_of(&self, node: NodeRef, offset: u32) -> Option<usize> {
        let s = &self.spans[*self.by_node.get(&node)?];
        let inside = offset as usize * if s.secret { BULLET.len_utf8() } else { 1 };
        (inside <= s.len).then(|| self.floor(s.start + inside))
    }

    fn floor(&self, offset: usize) -> usize {
        let mut i = offset.min(self.text.len());
        while !self.text.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    /// La unidad que contiene `offset` (la ultima si es el final).
    pub fn unit_at(&self, unit: Unit, offset: usize) -> Range<usize> {
        let len = self.text.len();
        if len == 0 {
            return 0..0;
        }
        let at = self.floor(offset.min(len - 1));
        match unit {
            Unit::Document => 0..len,
            Unit::Line => around(&self.lines, at, len),
            Unit::Paragraph => around(&self.paragraphs, at, len),
            Unit::Character | Unit::Word => {
                let chunk = self.chunk(at);
                around(&self.starts(unit, chunk.clone()), at, chunk.end)
            }
        }
    }

    /// El principio de la primera unidad despues de `offset`.
    pub fn next_start(&self, unit: Unit, offset: usize) -> Option<usize> {
        let len = self.text.len();
        if offset >= len {
            return None;
        }
        let end = self.unit_at(unit, offset).end;
        (end < len && unit != Unit::Document).then_some(end)
    }

    /// El principio de la ultima unidad antes de `offset`.
    pub fn prev_start(&self, unit: Unit, offset: usize) -> Option<usize> {
        let offset = self.floor(offset);
        if offset == 0 {
            return None;
        }
        let here = self.unit_at(unit, offset).start;
        if here < offset { Some(here) } else { Some(self.unit_at(unit, offset - 1).start) }
    }

    /// El trozo del parrafo en el que esta `at`. Los cortes no dependen de la consulta.
    fn chunk(&self, at: usize) -> Range<usize> {
        let p = around(&self.paragraphs, at, self.text.len());
        if p.len() <= 2 * CHUNK {
            return p;
        }
        // Cada corte, tras el primer blanco desde su multiplo; si no hay cerca, en el.
        let cut = |k: usize| -> usize {
            let from = p.start + k * CHUNK;
            if k == 0 {
                return p.start;
            }
            if from >= p.end {
                return p.end;
            }
            let from = self.floor(from);
            let blank = self.text[from..p.end].char_indices().take_while(|(i, _)| *i < 256).find(|(_, c)| c.is_whitespace());
            blank.map_or(from, |(i, c)| from + i + c.len_utf8())
        };
        // Un corte puede caer despues de `at` (tras un blanco) o justo en el (a mitad de caracter).
        let mut k = (at - p.start) / CHUNK;
        if at < cut(k) {
            k -= 1;
        } else if at >= cut(k + 1) {
            k += 1;
        }
        cut(k)..cut(k + 1)
    }

    /// Los principios de caracter o de palabra de un trozo. Una palabra se lleva los blancos que la
    /// siguen.
    fn starts(&self, unit: Unit, chunk: Range<usize>) -> Vec<usize> {
        let text = &self.text[chunk.clone()];
        let bounds = match unit {
            Unit::Word => (self.segmentation.words)(text),
            _ => (self.segmentation.graphemes)(text),
        };
        let blank = |i: usize| unit == Unit::Word && text[i..].starts_with(char::is_whitespace);
        let mut out = vec![chunk.start];
        out.extend(bounds.into_iter().filter(|&i| i > 0 && i < text.len() && !blank(i)).map(|i| chunk.start + i));
        out
    }
}

/// El trozo de `starts` (en orden, desde el principio de la zona) que contiene `at`.
fn around(starts: &[usize], at: usize, end: usize) -> Range<usize> {
    let i = starts.partition_point(|&s| s <= at);
    starts[i.saturating_sub(1)]..starts.get(i).copied().unwrap_or(end)
}
