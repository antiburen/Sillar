//! El desplazamiento de las cajas ancladas (css-anchor-position-1, "default scroll shift"): la
//! maqueta las coloca con todo sin desplazar y al pintar, apuntar y medir se mueven lo que se
//! haya movido su ancla respecto a ellas. No pide maquetar de nuevo.

use crate::Layout;
use crate::fragment::frag_flag;
use crate::geom::Rect;
use crate::query::Geometry;
use crate::tree::{Anchored, NONE};
use sillar_css::anchor::PositionVisibility;
use sillar_css::values::{Overflow, Position, Visibility};
use sillar_dom::Document;
use std::collections::HashSet;

/// De un ancla y de la caja que la sigue, los fragmentos colocados hasta donde se juntan.
struct Path {
    anchor: Vec<u32>,
    /// El primero es el de la propia caja.
    own: Vec<u32>,
    /// El ancla es una caja en linea: el primer paso es el del bloque con sus lineas.
    inline: bool,
}

impl Layout {
    fn follows_anchor(&self, b: u32) -> bool {
        self.tree.anchored.get(&b).is_some_and(Anchored::follows_scroll)
    }

    fn anchor_path(&self, g: &Geometry, q: u32) -> Option<Path> {
        let a = self.tree.anchored.get(&q).filter(|a| a.anchor != NONE)?.anchor;
        let first = |b: u32| g.fragments(b).next();
        // Un ancla en linea no tiene fragmento propio: va con el del bloque que tiene sus lineas.
        let (from, inline) = match first(a) {
            Some(i) => (i, false),
            None => (first(self.tree.b(a).host)?, true),
        };
        let up = |mut i: u32| {
            let mut all = Vec::new();
            while i != NONE {
                all.push(i);
                i = g.placed[i as usize].parent;
            }
            all
        };
        let (mut anchor, mut own) = (up(from), up(first(q)?));
        while !anchor.is_empty() && anchor.last() == own.last() {
            anchor.pop();
            own.pop();
        }
        (!own.is_empty()).then_some(Path { anchor, own, inline })
    }

    /// Cuanto se ha movido el fragmento `i` de donde lo puso la maqueta.
    fn moved(&self, g: &Geometry, i: u32) -> (f32, f32) {
        let (at, p) = (self.offset(g, i), g.placed[i as usize]);
        (at.0 - p.x, at.1 - p.y)
    }

    /// Lo que se ha movido el ancla de `q` respecto a ella, en los dos ejes.
    fn shift_of(&self, g: &Geometry, q: u32) -> (f32, f32) {
        let Some(path) = self.anchor_path(g, q) else {
            return (0.0, 0.0);
        };
        let mut s = (0.0, 0.0);
        for &i in &path.anchor {
            let d = self.moved(g, i);
            s = (s.0 + d.0, s.1 + d.1);
        }
        if path.inline
            && let Some(&i) = path.anchor.first()
        {
            let d = self.scroll_of(self.frag_in(g, i));
            s = (s.0 - d.0, s.1 - d.1);
        }
        for &i in &path.own[1..] {
            let d = self.moved(g, i);
            s = (s.0 - d.0, s.1 - d.1);
        }
        // La caja ya se mueve con su padre.
        let own = g.placed[path.own[0] as usize];
        if own.parent != NONE && self.frag_in(g, path.own[0]).flags & frag_flag::FIXED == 0 {
            let d = self.scroll_of(self.frag_in(g, own.parent));
            s = (s.0 + d.0, s.1 + d.1);
        }
        s
    }

    fn followed(&self, q: u32, s: (f32, f32)) -> (f32, f32) {
        let follows = self.tree.anchored.get(&q).map_or([false; 2], |a| a.follows);
        (if follows[0] { s.0 } else { 0.0 }, if follows[1] { s.1 } else { 0.0 })
    }

    /// Tras un desplazamiento: las cajas con alternativas que ya no caben con la suya se
    /// maquetan otra vez, sabiendo cuanto se ha movido su ancla.
    pub(crate) fn retry_anchored(&mut self, doc: &Document) {
        let mut again = Vec::new();
        for &q in self.tree.anchored.keys() {
            let b = self.tree.b(q);
            let Some(key) = b.node.map(|n| (n, b.part)) else { continue };
            let Some(choice) = self.tree.chosen.get(&key) else { continue };
            // El recorrido pide la geometria, que aqui aun es la de la ultima maqueta.
            let shift = self.shift_of(self.geo(), q);
            if shift != choice.shift {
                let out = self.tree.anchored.get(&q).is_some_and(|a| a.overflows(self.followed(q, shift)));
                again.push((q, key, shift, out));
            }
        }
        for (q, key, shift, out) in again {
            if let Some(c) = self.tree.chosen.get_mut(&key) {
                c.shift = shift;
            }
            if out {
                self.tree.bm(q).cache = None;
                self.tree.mark(doc, key.0);
            }
        }
    }

    /// El desplazamiento de la caja `b` por el de su ancla. Las cadenas de anclas se resuelven con
    /// una pila propia, y lo calculado vale hasta que algo se desplace o se maquete.
    pub(crate) fn anchor_shift(&self, b: u32) -> (f32, f32) {
        if let Some(s) = self.shifts.borrow().get(&b) {
            return s.unwrap_or_default();
        }
        if !self.follows_anchor(b) {
            return (0.0, 0.0);
        }
        let g = self.geo();
        let mut stack = vec![b];
        while let Some(&q) = stack.last() {
            let state = self.shifts.borrow().get(&q).copied();
            if state == Some(None) || state.is_none() {
                if state.is_none() {
                    // Antes, las ancladas que haya por el camino.
                    self.shifts.borrow_mut().insert(q, None);
                    let before = stack.len();
                    if let Some(path) = self.anchor_path(g, q) {
                        let known = self.shifts.borrow();
                        let steps = path.anchor.iter().chain(path.own.iter().skip(1)).map(|&i| self.frag_in(g, i).bx);
                        stack.extend(steps.filter(|&x| self.follows_anchor(x) && !known.contains_key(&x)));
                    }
                    if stack.len() > before {
                        continue;
                    }
                }
                let s = self.followed(q, self.shift_of(g, q));
                self.shifts.borrow_mut().insert(q, Some(s));
            }
            stack.pop();
        }
        self.shifts.borrow().get(&b).copied().flatten().unwrap_or_default()
    }

    /// Con que se mueve al desplazar el documento una caja que sigue a su ancla: `None` si no
    /// sigue a ninguna; si no, si va fija a la pantalla o hay que repintarla.
    pub(crate) fn anchor_space(&self, g: &Geometry, i: u32) -> Option<AnchorSpace> {
        let q = self.frag_in(g, i).bx;
        let a = self.tree.anchored.get(&q).filter(|a| a.follows_scroll())?;
        let path = self.anchor_path(g, q)?;
        let steps = || path.anchor.iter().map(|&k| self.frag_in(g, k));
        if steps().any(|f| f.bx != NONE && (self.tree.paint_style(f.bx).layout.position == Position::Sticky || self.follows_anchor(f.bx))) {
            return Some(AnchorSpace::Repaint);
        }
        let fixed = steps().any(|f| f.flags & frag_flag::FIXED != 0);
        let own = self.frag_in(g, i).flags & frag_flag::FIXED != 0;
        Some(match (a.follows[0] && a.follows[1], fixed) {
            (true, true) => AnchorSpace::Screen,
            (true, false) => AnchorSpace::Document,
            (false, _) if fixed != own => AnchorSpace::Repaint,
            (false, true) => AnchorSpace::Screen,
            (false, false) => AnchorSpace::Document,
        })
    }
}

impl Layout {
    /// Las cajas ancladas que no se ven ni se apuntan, con lo que llevan dentro
    /// (`position-visibility`). `order` es el puesto de cada caja en el arbol: un ancla va antes
    /// que quien se ancla a ella, asi que las cadenas salen en una vuelta.
    pub(crate) fn hidden_anchored(&self, g: &Geometry, order: &[u32]) -> HashSet<u32> {
        let mut all: Vec<(u32, u32, u32)> = self.tree.anchored.keys().map(|&b| (self.tree.b(b).style().top_layer, order[b as usize], b)).collect();
        all.sort_unstable();
        let mut hidden = HashSet::new();
        for (_, _, q) in all {
            let Some(a) = self.tree.anchored.get(&q) else { continue };
            let want = self.tree.b(q).style().anchoring.position_visibility;
            let out = want.has(PositionVisibility::ANCHOR_VALID) && a.invalid
                || want.has(PositionVisibility::NO_OVERFLOW) && a.overflows(self.anchor_shift(q))
                || want.has(PositionVisibility::ANCHOR_VISIBLE) && a.anchor != NONE && !self.anchor_in_sight(g, q, a.anchor, &hidden);
            if out {
                hidden.insert(q);
            }
        }
        hidden
    }

    /// El ancla por defecto de `q` se ve: ni es invisible ni esta en algo oculto, y no la recorta
    /// entera ninguna caja que haya entre ella y el bloque contenedor de `q`.
    fn anchor_in_sight(&self, g: &Geometry, q: u32, anchor: u32, hidden: &HashSet<u32>) -> bool {
        if self.tree.paint_style(anchor).inherited.visibility != Visibility::Visible {
            return false;
        }
        let mut up = anchor;
        while up != NONE && !hidden.is_empty() {
            if hidden.contains(&up) {
                return false;
            }
            up = self.tree.b(up).parent;
        }
        let Some(path) = self.anchor_path(g, q) else { return true };
        let Some(&first) = path.anchor.first() else { return true };
        let f = self.frag_in(g, first);
        // Un ancla en linea se mide como el bloque que tiene sus lineas.
        let mut r = Rect::new(0.0, 0.0, f.w, f.h);
        let fixed = self.frag_in(g, path.own[0]).flags & frag_flag::FIXED != 0;
        for &i in &path.anchor {
            let (dx, dy) = self.offset(g, i);
            r = r.shift(dx, dy);
            let p = g.placed[i as usize].parent;
            if p == NONE {
                break;
            }
            let c = self.frag_in(g, p);
            if c.bx == NONE {
                continue;
            }
            // El viewport solo estorba a lo que va fijo a el.
            let viewport = c.flags & frag_flag::VIEWPORT != 0;
            let between = if viewport { fixed } else { !path.own.contains(&p) };
            if !between {
                continue;
            }
            let (x, y) = self.overflow_of(c.bx);
            let port = c.padding_box();
            let seen = |lo: f32, len: f32, from: f32, to: f32| {
                let shared = (lo + len).min(to) - lo.max(from);
                shared > 0.0 || (len == 0.0 && shared >= 0.0)
            };
            if (viewport || x != Overflow::Visible) && !seen(r.x, r.w, port.x, port.right())
                || (viewport || y != Overflow::Visible) && !seen(r.y, r.h, port.y, port.bottom())
            {
                return false;
            }
        }
        true
    }
}

/// Ver [`Layout::anchor_space`].
pub(crate) enum AnchorSpace {
    Document,
    Screen,
    Repaint,
}
