//! Donde esta cada nodo y cada trozo de linea de su texto, para la accesibilidad: en una sola
//! pasada por los fragmentos, porque preguntar nodo a nodo cuesta el cuadrado de lo que hay en
//! un parrafo.

use crate::Layout;
use crate::classify::has_transform;
use crate::fragment::{ItemKind, frag_flag};
use crate::geom::{Affine, Rect};
use crate::paint::{reference_box, transform_of};
use crate::tree::{NONE, Part};
use sillar_css::values::Overflow;
use sillar_dom::NodeId;
use std::collections::HashMap;
use std::ops::Range;

/// Un trozo de un texto en una linea: sus bytes en el DOM.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub text: Range<usize>,
    pub new_line: bool,
    pub rect: Rect,
}

/// Donde esta un nodo, en coordenadas del viewport.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Area {
    /// Con sus transformaciones y recortado por lo que no se desplaza.
    pub rect: Rect,
    /// Cuanto se ha desplazado, si lo desplaza el usuario.
    pub scroll: Option<(f32, f32)>,
    /// No se mueve con lo que desplaza a sus antepasados.
    pub fixed: bool,
    pub pieces: Vec<Piece>,
    seen: bool,
}

impl Area {
    fn add(&mut self, r: Rect) {
        self.rect = if std::mem::replace(&mut self.seen, true) { self.rect.union(r) } else { r };
    }
}

fn clipped(r: Rect, to: Option<Rect>) -> Rect {
    let Some(c) = to else { return r };
    let (x, y) = (r.x.clamp(c.x, c.right()), r.y.clamp(c.y, c.bottom()));
    Rect::new(x, y, (r.right().min(c.right()) - x).max(0.0), (r.bottom().min(c.bottom()) - y).max(0.0))
}

/// Lo que un fragmento pasa a los suyos.
#[derive(Clone, Copy)]
struct Down {
    m: Affine,
    clip: Option<Rect>,
    fixed: bool,
}

impl Layout {
    /// Tamano del viewport y desplazamiento del documento.
    pub fn view(&self) -> ((f32, f32), (f32, f32)) {
        (self.viewport, self.root_scroll)
    }

    /// El sitio de cada nodo con caja o con texto en alguna linea.
    pub fn areas(&self) -> HashMap<(NodeId, Part), Area> {
        let mut out: HashMap<(NodeId, Part), Area> = HashMap::new();
        if self.root == NONE {
            return out;
        }
        let g = self.geo();
        let mut down: Vec<Down> = Vec::with_capacity(g.placed.len());
        // Van en preorden: el padre ya esta.
        for i in 0..g.placed.len() as u32 {
            let p = g.placed[i as usize];
            let f = self.frag_in(g, i);
            let up = down.get(p.parent as usize).copied().unwrap_or(Down { m: Affine::IDENTITY, clip: None, fixed: false });
            let mut own = Affine::IDENTITY;
            let auxiliary = f.flags & (frag_flag::VIEWPORT | frag_flag::TABLE_GRID) != 0;
            if !auxiliary {
                let st = self.tree.paint_style(f.bx);
                if let Some(a) = self.island_matrix(f.bx) {
                    own = a;
                } else if has_transform(st) {
                    own = transform_of(st, reference_box(st, f), self.motion(g, i));
                }
            }
            let (dx, dy) = self.offset(g, i);
            let m = up.m.then_outer(Affine::translate(dx, dy).then_outer(own));
            let fixed = up.fixed || f.flags & frag_flag::FIXED != 0;
            let mut below = Down { m, clip: up.clip, fixed };
            let b = (!auxiliary).then(|| self.tree.b(f.bx));
            if let Some(b) = b {
                let o = self.overflow_of(f.bx);
                let scrolls = |o| matches!(o, Overflow::Auto | Overflow::Scroll);
                let user = self.scrolls_boxes(f.bx) && (scrolls(o.0) || scrolls(o.1));
                if let Some(node) = b.node.filter(|_| b.part != Part::Anonymous) {
                    let area = out.entry((node, b.part)).or_default();
                    area.add(clipped(m.bounds(Rect::new(0.0, 0.0, f.w, f.h)), up.clip));
                    area.fixed = fixed;
                    if user && b.part == Part::Element {
                        area.scroll = Some(self.scroll_of(f));
                    }
                }
                if user {
                    // Lo de dentro lo recorta y desplaza quien lo recibe.
                    (below.clip, below.fixed) = (None, false);
                } else if o.0 != Overflow::Visible || o.1 != Overflow::Visible {
                    below.clip = Some(clipped(m.bounds(f.padding_box()), up.clip));
                }
            }
            down.push(below);
            let Some(lines) = &f.lines else { continue };
            let Some(content) = self.tree.b(f.bx).inline.as_ref() else { continue };
            let turned = f.flags & frag_flag::TURNED_LINES != 0;
            let space = if turned { m.then_outer(Affine { a: 0.0, b: 1.0, c: -1.0, d: 0.0, e: f.w, f: 0.0 }) } else { m };
            for line in &lines.lines {
                let items = lines.items_of(line);
                let range = |k: ItemKind| match k {
                    ItemKind::Text { run, start, end } => Some(content.text_range(&content.runs[run as usize], (start, end))),
                    _ => None,
                };
                let first = items.iter().filter_map(|k| Some(range(k.kind)?.start)).min();
                for k in items {
                    if matches!(k.kind, ItemKind::Extra { .. } | ItemKind::Atomic { .. }) {
                        continue;
                    }
                    let b = self.tree.b(k.bx);
                    let Some(node) = b.node.filter(|_| b.part != Part::Anonymous) else { continue };
                    let r = if turned { Rect::new(k.rect.y, f.w - k.rect.x - k.rect.w, k.rect.h, k.rect.w) } else { k.rect };
                    let rect = clipped(space.bounds(r), below.clip);
                    let area = out.entry((node, b.part)).or_default();
                    area.add(rect);
                    area.fixed = below.fixed;
                    let Some(t) = range(k.kind).filter(|t| t.start < t.end) else { continue };
                    let (Some((_, from)), Some((_, to))) = (content.to_dom(t.start), content.to_dom(t.end - 1)) else { continue };
                    area.pieces.push(Piece { text: from..to + 1, new_line: first == Some(t.start), rect });
                }
            }
        }
        out
    }
}
