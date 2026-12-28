//! Cambios de `transform`, `translate`, `rotate` o `scale`: ninguna caja cambia de sitio ni de
//! tamano, solo lo que se pinta y el area desplazable de los fragmentos que la contienen.

use crate::classify;
use crate::engine::{Engine, margins, rtl};
use crate::fragment::{Frag, frag_flag};
use crate::geom::Rect;
use crate::tree::{Kind, NONE, flag::*};
use crate::{Layout, limits};
use sillar_css::ComputedStyle;
use sillar_css::values::Overflow;
use sillar_dom::{Document, NodeId};
use std::collections::HashSet;
use std::rc::Rc;

/// Una caja cuyo estilo cambia sin recolocar nada.
struct Target {
    node: NodeId,
    bx: u32,
    style: Rc<ComputedStyle>,
}

impl Engine<'_> {
    /// El area desplazable que la colocacion le daria a `f` con lo que tienen ahora sus hijos.
    fn recomputed_overflow(&self, f: &Frag) -> Rect {
        if f.flags & frag_flag::VIEWPORT != 0 {
            let mut r = f.padding_box();
            for k in f.kids.iter().filter(|k| self.f.get(k.frag).flags & frag_flag::FIXED == 0) {
                // La raiz va la primera y lleva debajo su margen inferior.
                if self.f.get(k.frag).bx == self.t.root {
                    let mut c = self.visible_overflow(f, k);
                    c.h += margins(&self.st(self.t.root), (self.vw - f.gutter.0).max(0.0)).used().b.max(0.0);
                    r = r.union(c);
                } else {
                    r = self.with_child_overflow(r, f, k);
                }
            }
            return Rect::new(0.0, 0.0, r.right().max(0.0), r.bottom().max(0.0));
        }
        let r = self.content_overflow(f);
        if self.scrolls(f.bx) { self.padded_overflow(f, r, f.padding) } else { r }
    }

    /// Las barras `auto` que tiene `f` son las que pide su area desplazable. Si no, colocar de
    /// cero podria ponerlas de otra forma.
    fn bars_hold(&self, f: &Frag) -> bool {
        let viewport = f.flags & frag_flag::VIEWPORT != 0;
        let o = if viewport {
            let auto = |o| if o == Overflow::Visible { Overflow::Auto } else { o };
            let o = self.t.viewport_overflow;
            (auto(o.0), auto(o.1))
        } else if self.scrolls(f.bx) {
            self.overflow(f.bx)
        } else {
            return true;
        };
        let auto = (o.0 == Overflow::Auto, o.1 == Overflow::Auto);
        if !auto.0 && !auto.1 {
            return true;
        }
        // Una barra que solo se justifica con la otra puesta no saldria empezando sin ninguna: cada
        // una tiene que hacer falta con el hueco entero, o por culpa de la otra.
        let (p, r) = (f.padding_box(), f.overflow);
        if r.x < p.x - 0.05 && rtl(&self.st(f.bx)) {
            return false;
        }
        let over = (r.right() - p.right(), r.bottom() - p.bottom());
        let alone = (o.0 == Overflow::Scroll || over.0 > f.gutter.0 + 0.05, o.1 == Overflow::Scroll || over.1 > f.gutter.1 + 0.05);
        let holds = |auto: bool, gutter: f32, alone: bool, other: bool, over: f32| !auto || (gutter > 0.0) == (alone || (other && over > 0.05));
        holds(auto.0, f.gutter.1, alone.0, alone.1, over.0) && holds(auto.1, f.gutter.0, alone.1, alone.0, over.1)
    }

    /// Fragmentos de las cajas de `path` bajo `i`, cada uno detras de los suyos.
    fn path_frags(&self, i: u32, path: &HashSet<u32>, found: &mut HashSet<u32>, out: &mut Vec<u32>) {
        for k in &self.f.get(i).kids {
            let b = self.f.get(k.frag).bx;
            found.insert(b);
            if path.contains(&b) {
                self.path_frags(k.frag, path, found, out);
            }
        }
        out.push(i);
    }
}

impl Layout {
    /// Aplica los cambios apartados por `Tree::scan_styles` sin volver a colocar nada. Si alguno
    /// puede mover cajas, poner o quitar barras o no se sabe rehacer igual que la colocacion,
    /// devuelve `false` y hay que colocar.
    pub(crate) fn reshape(&mut self, doc: &Document, moved: &[(NodeId, Rc<ComputedStyle>)]) -> bool {
        if self.root == NONE || self.tree.vertical || !self.tree.snaps.is_empty() || self.root_snaps() {
            return false;
        }
        let mut targets = Vec::with_capacity(moved.len());
        // Las cajas que contienen a las que cambian.
        let mut path = HashSet::new();
        for (node, style) in moved {
            let Some(bx) = self.tree.box_of(*node) else { return false };
            let b = self.tree.b(bx);
            if bx == self.tree.root || self.tree.body == Some(bx) || b.is(ISLAND | TURNED | SPILLED) {
                return false;
            }
            let toggled = classify::contains_fixed(self.tree.paint_style(bx)) != classify::contains_fixed(style);
            // Al dejar de ser bloque contenedor, o empezar a serlo, solo se mueve lo posicionado.
            if toggled && b.kind != Kind::Inline && self.tree.holds_positioned(bx) {
                return false;
            }
            let mut up = vec![b.parent, b.host];
            while let Some(a) = up.pop() {
                if a != NONE && path.insert(a) {
                    let x = self.tree.b(a);
                    if x.is(ISLAND | TURNED | SPILLED | MULTICOL) {
                        return false;
                    }
                    up.extend([x.parent, x.host]);
                }
            }
            // Una tabla son dos fragmentos de la misma caja, uno dentro de otro.
            if b.kind == Kind::Table {
                path.insert(bx);
            }
            targets.push(Target { node: *node, bx, style: style.clone() });
        }
        // La lista hecha se puede conservar si nada mas de ella depende de las matrices.
        let same_list = self.tree.islands.is_empty()
            && self.tree.anchored.is_empty()
            && !self.tree.hides_backs
            && targets.iter().all(|t| classify::only_matrices_differ(self.tree.paint_style(t.bx), &t.style));
        let scrolls = (self.root_scroll, self.scroll.clone());
        let root = self.root;
        let repl = self.replaced.clone();
        let e = self.engine(doc, &*repl, limits::LAYOUT_BUDGET, (0.0, 0.0));
        let mut frags = Vec::new();
        let mut found = HashSet::new();
        e.path_frags(root, &path, &mut found, &mut frags);
        // Un fragmento que no cuelga de sus antepasados no se sabria a quien afecta.
        if targets.iter().any(|t| e.t.b(t.bx).kind != Kind::Inline && !found.contains(&t.bx)) {
            return false;
        }
        // Con los estilos de antes tiene que salir lo que hay.
        if frags.iter().any(|&i| e.recomputed_overflow(e.f.get(i)) != e.f.get(i).overflow) {
            return false;
        }
        for t in &targets {
            e.t.restyle_in_place(t.node, t.bx, &t.style);
        }
        for &i in &frags {
            let overflow = e.recomputed_overflow(e.f.get(i));
            e.f.get_mut(i).overflow = overflow;
            // Aunque su area no cambie: la primera vuelta, sin barras, si puede haber cambiado.
            if !e.bars_hold(e.f.get(i)) {
                return false;
            }
        }
        // Las otras medidas guardadas de esas cajas llevan el area de antes.
        let current: HashSet<u32> = frags.iter().copied().collect();
        for &b in &path {
            if let Some(c) = &mut e.t.bm(b).cache {
                c.open.retain(|x| current.contains(&x.1));
                c.fixed.retain(|x| current.contains(&x.1));
            }
        }
        self.clamp_scrolls();
        if same_list && scrolls == (self.root_scroll, self.scroll.clone()) {
            self.repaint_matrices(&targets.iter().map(|t| t.bx).collect());
        } else {
            self.forget_paint();
        }
        true
    }
}
