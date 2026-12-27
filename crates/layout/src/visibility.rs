//! La visibilidad de `IntersectionObserver` v2: un elemento esta a la vista **sin dudas**, es
//! decir, se pinta sin transformaciones que no sean un desplazamiento o una ampliacion
//! proporcional, sin opacidad, filtros, mezclas, mascaras ni recortes de forma en el o en sus
//! antecesores, y nada de lo que se pinta despues cae encima. Ante cualquier cosa que no se sepa
//! comprobar, la respuesta es `false`.
//!
//! Lo que tapa se mide con lo que ocupa su pintura (con sombras, contornos y filtros). Cuenta
//! toda caja que no este oculta con `visibility` ni con `opacity: 0` (que no pintan nada, como en
//! Chrome), aunque no tenga fondo o lleve `pointer-events: none`.

use crate::Layout;
use crate::fragment::frag_flag;
use crate::geom::{Affine, Rect};
use crate::paint::{PaintItem, PaintKind, clip_rect, effects, local_matrix};
use crate::tree::NONE;
use sillar_css::ComputedStyle;
use sillar_css::values::*;
use sillar_dom::NodeId;
use std::collections::HashMap;

/// Lado de cada casilla del indice de lo pintado.
const CELL: f32 = 256.0;
/// Casillas que puede ocupar algo antes de ir a la lista de lo grande.
const MAX_CELLS: i64 = 64;
/// Comparaciones por llamada: una pagina hecha para que cueste el cuadrado se queda sin
/// respuesta (`false`), no sin recursos.
const MAX_CHECKS: usize = 4_000_000;
/// Trozos propios fuera de la caja que se miran de cada objetivo; con mas, se unen.
const MAX_OUTSIDE: usize = 32;
/// Lo que ocupa algo cuyo alcance no se conoce.
const EVERYWHERE: Rect = Rect { x: -1e7, y: -1e7, w: 2e7, h: 2e7 };

/// Algo pintado, donde queda en el viewport.
struct Drawn {
    at: usize,
    bx: u32,
    r: Rect,
}

/// Indice por casillas de lo pintado, en orden.
#[derive(Default)]
struct Grid {
    cells: HashMap<(i32, i32), Vec<u32>>,
    big: Vec<u32>,
}

impl Grid {
    fn span(r: Rect) -> (i32, i32, i32, i32) {
        let cell = |v: f32| (v / CELL).floor().clamp(-1e6, 1e6) as i32;
        (cell(r.x), cell(r.y), cell(r.right()), cell(r.bottom()))
    }

    fn area((x0, y0, x1, y1): (i32, i32, i32, i32)) -> i64 {
        (i64::from(x1) - i64::from(x0) + 1) * (i64::from(y1) - i64::from(y0) + 1)
    }

    fn add(&mut self, k: u32, r: Rect) {
        let span = Self::span(r);
        if Self::area(span) > MAX_CELLS {
            self.big.push(k);
            return;
        }
        for x in span.0..=span.2 {
            for y in span.1..=span.3 {
                self.cells.entry((x, y)).or_default().push(k);
            }
        }
    }
}

/// Se tocan con algo de superficie: compartir un borde no es taparse.
fn overlap(a: Rect, b: Rect) -> bool {
    let i = a.intersect(b);
    i.w > 0.02 && i.h > 0.02
}

fn grow(r: Rect, by: f32) -> Rect {
    Rect::new(r.x - by, r.y - by, r.w + 2.0 * by, r.h + 2.0 * by)
}

/// La matriz no sale del plano.
fn planar(m: &Matrix) -> bool {
    [2, 3, 6, 7, 8, 9, 11, 14].iter().all(|&k| m[k].abs() < 1e-6) && (m[10] - 1.0).abs() < 1e-6 && (m[15] - 1.0).abs() < 1e-6
}

/// Solo desplaza o amplia por igual los dos ejes.
fn translates_or_grows(m: &Affine) -> bool {
    m.b.abs() < 1e-4 && m.c.abs() < 1e-4 && (m.a - m.d).abs() < 1e-4 && m.a >= 1.0 - 1e-4
}

/// Lo que un filtro puede extender lo pintado.
fn filter_reach(ops: &[FilterOp]) -> f32 {
    ops.iter()
        .map(|op| match op {
            FilterOp::Blur(r) => 3.0 * r.max(0.0),
            FilterOp::DropShadow(s) => s.x.abs().max(s.y.abs()) + 2.0 * s.blur.max(0.0),
            FilterOp::Url(_) => EVERYWHERE.w,
            _ => 0.0,
        })
        .sum()
}

impl Layout {
    /// De cada objetivo (un elemento y la parte de el que se ve en el viewport), si se ve sin
    /// dudas. `svg` dice de un `<svg>` hasta donde dibujan sus elementos visibles (`Some(None)`,
    /// que no se sabe); de lo demas, `None`.
    pub fn unoccluded(&self, targets: &[(NodeId, Rect)], svg: &dyn Fn(NodeId) -> Option<Option<Rect>>) -> Vec<bool> {
        // Varios observadores del mismo elemento preguntan lo mismo: se mira una vez, o se
        // repetiria el trabajo y se gastaria el tope de comprobaciones.
        let mut index = HashMap::new();
        let mut once = Vec::new();
        let of: Vec<usize> = targets
            .iter()
            .map(|&(n, a)| {
                *index.entry((n, [a.x, a.y, a.w, a.h].map(f32::to_bits))).or_insert_with(|| {
                    once.push((n, a));
                    once.len() - 1
                })
            })
            .collect();
        if once.len() < targets.len() {
            let seen = self.unoccluded(&once, svg);
            return of.into_iter().map(|k| seen[k]).collect();
        }
        let mut out = vec![false; targets.len()];
        let mut wanted: HashMap<NodeId, Vec<usize>> = HashMap::new();
        for (k, &(node, area)) in targets.iter().enumerate() {
            if area.w > 0.0 && area.h > 0.0 && self.untouched(node) {
                wanted.entry(node).or_default().push(k);
            }
        }
        if wanted.is_empty() {
            return out;
        }
        // Lo que queda bajo las barras del viewport no se ve: no cuenta como parte de nadie.
        let bars = self.paint().iter().rev().filter(|i| i.kind == PaintKind::Scrollbars);
        let gutter = bars.filter_map(|i| self.frag_at(i.placed)).find(|f| f.flags & frag_flag::VIEWPORT != 0).map_or((0.0, 0.0), |f| f.gutter);
        let view = Rect::new(0.0, 0.0, self.viewport.0 - gutter.0, self.viewport.1 - gutter.1);
        // Lo pintado, el primer trozo de cada objetivo y los suyos que se salen de su caja.
        let mut drawn: Vec<Drawn> = Vec::new();
        let mut first: Vec<Option<usize>> = vec![None; targets.len()];
        let mut bent = vec![false; targets.len()];
        let mut outside: Vec<Vec<(usize, Rect)>> = vec![Vec::new(); targets.len()];
        // Transformacion, recorte y alcance de los filtros en cada nivel abierto.
        let mut spaces = vec![Affine::IDENTITY];
        let mut clips = vec![EVERYWHERE];
        let mut reaches = vec![0.0f32];
        // Grupos abiertos con `opacity: 0`: lo de dentro no se pinta y no tapa.
        let mut clear = 0usize;
        let mut cleared: Vec<bool> = Vec::new();
        let mut parts = Vec::new();
        let mut seen = Vec::new();
        // El ultimo trozo (mas uno) en el que entro cada objetivo en `seen`.
        let mut taken = vec![0; targets.len()];
        for (at, i) in self.paint().iter().enumerate() {
            let space = spaces.last().copied().unwrap_or(Affine::IDENTITY);
            let clip = clips.last().copied().unwrap_or(EVERYWHERE);
            let reach = reaches.last().copied().unwrap_or(0.0);
            match i.kind {
                PaintKind::PushTransform(m) => spaces.push(m.then_outer(space)),
                PaintKind::PopTransform => {
                    spaces.pop();
                }
                PaintKind::PushClip => clips.push(clip.intersect(space.bounds(i.rect))),
                PaintKind::PopClip => {
                    clips.pop();
                }
                PaintKind::PushLayer => {
                    let st = (i.bx != NONE).then(|| self.tree.paint_style(i.bx));
                    let cut = st.and_then(|s| clip_rect(s, i.rect)).map_or(clip, |r| clip.intersect(space.bounds(r)));
                    clips.push(cut);
                    reaches.push(reach + st.map_or(0.0, |s| filter_reach(&s.effects.filter)));
                    let gone = st.is_some_and(|s| s.effects.opacity.0 <= 0.0);
                    cleared.push(gone);
                    clear += usize::from(gone);
                }
                PaintKind::PopLayer => {
                    clips.pop();
                    reaches.pop();
                    clear -= usize::from(cleared.pop().unwrap_or(false));
                }
                _ => {
                    if i.bx == NONE || clear > 0 {
                        continue;
                    }
                    parts.clear();
                    self.ink(i, svg, &mut parts);
                    if parts.is_empty() {
                        continue;
                    }
                    // Los objetivos a los que pertenece.
                    seen.clear();
                    let mut b = i.bx;
                    while b != NONE {
                        let x = self.tree.b(b);
                        if let Some(ks) = x.node.and_then(|n| wanted.get(&n)) {
                            for &k in ks {
                                if taken[k] != at + 1 {
                                    taken[k] = at + 1;
                                    seen.push(k);
                                }
                            }
                        }
                        b = x.parent;
                    }
                    for &part in &parts {
                        let mut r = space.bounds(part).intersect(clip);
                        if r.w <= 0.0 || r.h <= 0.0 {
                            continue;
                        }
                        if reach > 0.0 {
                            r = grow(r, reach);
                        }
                        for &k in &seen {
                            let own = r.intersect(view);
                            let inside = grow(targets[k].1, 1.0);
                            if own.w > 0.0 && own.h > 0.0 && inside.union(own) != inside {
                                match &mut outside[k] {
                                    list if list.len() < MAX_OUTSIDE => list.push((at, own)),
                                    list => {
                                        if let Some(last) = list.last_mut() {
                                            last.1 = last.1.union(own);
                                        }
                                    }
                                }
                            }
                        }
                        drawn.push(Drawn { at, bx: i.bx, r });
                    }
                    for &k in &seen {
                        if first[k].is_none() {
                            first[k] = Some(at);
                            bent[k] = !translates_or_grows(&space);
                        }
                    }
                }
            }
        }
        let mut grid = Grid::default();
        for (k, d) in drawn.iter().enumerate() {
            grid.add(k as u32, d.r);
        }
        let mut checks = 0usize;
        for (node, ks) in &wanted {
            for &k in ks {
                let Some(from) = first[k].filter(|_| !bent[k]) else { continue };
                out[k] = !self.covered(&drawn, &grid, *node, from, targets[k].1, &mut checks)
                    && !outside[k].iter().any(|&(at, r)| self.covered(&drawn, &grid, *node, at, r, &mut checks));
            }
        }
        out
    }

    /// Algo que no es de `node`, pintado despues de `from`, cae sobre `area`.
    fn covered(&self, drawn: &[Drawn], grid: &Grid, node: NodeId, from: usize, area: Rect, checks: &mut usize) -> bool {
        let own = |mut b: u32| {
            while b != NONE {
                let x = self.tree.b(b);
                if x.node == Some(node) {
                    return true;
                }
                b = x.parent;
            }
            false
        };
        // De atras adelante, hasta llegar a donde empieza el objetivo.
        let mut over = |list: &[u32]| {
            for &k in list.iter().rev() {
                let d = &drawn[k as usize];
                if d.at <= from {
                    break;
                }
                *checks += 1;
                if *checks > MAX_CHECKS || overlap(d.r, area) && !own(d.bx) {
                    return true;
                }
            }
            false
        };
        if over(&grid.big) {
            return true;
        }
        let span = Grid::span(area);
        if Grid::area(span) > MAX_CELLS {
            return grid.cells.values().any(|c| over(c));
        }
        (span.0..=span.2).any(|x| (span.1..=span.3).any(|y| grid.cells.get(&(x, y)).is_some_and(|c| over(c))))
    }

    /// Ni el elemento ni sus antecesores llevan algo que cambie como se ve.
    fn untouched(&self, node: NodeId) -> bool {
        let Some(mut b) = self.tree.box_of(node) else { return false };
        if self.tree.paint_style(b).inherited.visibility != Visibility::Visible {
            return false;
        }
        while b != NONE {
            let st = self.tree.paint_style(b);
            if effects(st) || !planar(&local_matrix(st, Rect::new(0.0, 0.0, 100.0, 100.0), None)) {
                return false;
            }
            b = self.tree.b(b).parent;
        }
        true
    }

    /// Lo que ocupa la pintura de `i`, en sus coordenadas.
    fn ink(&self, i: &PaintItem, svg: &dyn Fn(NodeId) -> Option<Option<Rect>>, out: &mut Vec<Rect>) {
        if matches!(i.kind, PaintKind::Canvas | PaintKind::PushAnchor(_) | PaintKind::PopAnchor) {
            return;
        }
        let st = self.tree.paint_style(i.bx);
        // Lo oculto no se pinta.
        if st.inherited.visibility != Visibility::Visible {
            return;
        }
        // Un `<svg>` sin recorte dibuja tambien fuera de su caja.
        if i.kind == PaintKind::Replaced
            && let Some(node) = self.tree.b(i.bx).node
            && let Some(drawn) = svg(node)
        {
            let visible = st.layout.overflow_x == Overflow::Visible;
            // Lo que no se sabe, si recorta, no sale de su caja.
            let drawn = drawn.map(|r| if visible { r } else { r.intersect(i.rect) }).or((!visible).then_some(i.rect));
            match drawn {
                None => out.push(EVERYWHERE),
                Some(r) if r.w > 0.0 && r.h > 0.0 => out.push(r.union(i.rect)),
                Some(_) => out.push(i.rect),
            }
            return;
        }
        match i.kind {
            PaintKind::Box { .. } | PaintKind::InlineBox { .. } => out.push(boxed(st, i.rect)),
            PaintKind::Text | PaintKind::Extra { .. } | PaintKind::Symbol => out.push(lettered(st, i.rect)),
            PaintKind::Replaced => out.push(i.rect),
            PaintKind::CollapsedBorders => out.extend(self.collapsed_borders(i).iter().map(|b| b.0)),
            PaintKind::ColumnRules => out.extend(self.column_rules(i)),
            PaintKind::Scrollbars => {
                let (x, y) = self.frag_at(i.placed).map_or((0.0, 0.0), |f| f.gutter);
                let r = i.rect;
                if x > 0.0 {
                    out.push(Rect::new(r.right() - x, r.y, x, r.h));
                }
                if y > 0.0 {
                    out.push(Rect::new(r.x, r.bottom() - y, r.w, y));
                }
            }
            PaintKind::Outline => {
                let s = &st.surround;
                if s.outline_style == OutlineStyle::None {
                    return;
                }
                let w = if s.outline_style == OutlineStyle::Auto { 2.0 } else { s.outline_width.0 };
                let d = s.outline_offset.0.max(-i.rect.w.min(i.rect.h) / 2.0);
                if w > 0.0 {
                    let (o, n) = (grow(i.rect, d + w), grow(i.rect, d));
                    out.push(Rect::new(o.x, o.y, o.w, w));
                    out.push(Rect::new(o.x, n.bottom(), o.w, w));
                    out.push(Rect::new(o.x, n.y, w, n.h.max(0.0)));
                    out.push(Rect::new(n.right(), n.y, w, n.h.max(0.0)));
                }
            }
            _ => {}
        }
    }
}

/// Una caja con sus sombras y lo que su imagen de borde sale de ella.
fn boxed(st: &ComputedStyle, r: Rect) -> Rect {
    let mut out = r;
    for s in st.effects.box_shadow.iter().filter(|s| !s.inset) {
        out = out.union(grow(r.shift(s.x, s.y), 1.5 * s.blur.max(0.0) + s.spread.max(0.0)));
    }
    if st.surround.border_image_source != Image::None {
        let edge = st.surround.border_image_outset.sides.iter().map(|s| match s {
            // Un numero va en anchos de borde; el mayor ancho posible lo acota.
            ImageSide::Number(n) => {
                let w = &st.surround;
                n * w.border_top_width.0.max(w.border_right_width.0).max(w.border_bottom_width.0).max(w.border_left_width.0)
            }
            ImageSide::Length(l) => l.resolve_non_negative(0.0),
            ImageSide::Auto => 0.0,
        });
        out = out.union(grow(r, edge.fold(0.0, f32::max)));
    }
    out
}

/// Un trozo de texto con sus sombras, su trazo, sus marcas y lo que la cursiva se sale.
fn lettered(st: &ComputedStyle, r: Rect) -> Rect {
    let size = st.font.font_size.0;
    let mut around = st.rare.webkit_text_stroke_width.0.max(0.0);
    if st.rare.text_emphasis_style != EmphasisStyle::None {
        around += size * 0.75;
    }
    if st.font.font_style != FontStyle::Normal {
        around = around.max(size * 0.15);
    }
    let base = if around > 0.0 { grow(r, around) } else { r };
    st.text.text_shadow.iter().fold(base, |out, s| out.union(grow(base.shift(s.x, s.y), 1.5 * s.blur.max(0.0))))
}
