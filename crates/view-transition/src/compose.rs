//! Lo que se pinta durante la transicion: de cada grupo, su caja con los estilos calculados de
//! sus pseudoelementos, la imagen de antes y el elemento vivo de despues.

use crate::{Group, Place, Transition};
use sillar_css::values::{AutoInteger, Display, Size, Visibility};
use sillar_css::{ComputedStyle, PseudoElement, StyleEngine};
use sillar_dom::NodeId;
use sillar_gfx::DisplayList;
use sillar_layout::{Affine, Rect, box_transform};
use std::rc::Rc;

/// Donde pinta quien tiene las ordenes. Las longitudes, en pixeles del dispositivo.
pub trait Surface {
    /// Hasta donde hay abierto, para [`Surface::close`].
    fn mark(&mut self) -> usize;
    /// Cierra lo abierto desde `mark`.
    fn close(&mut self, mark: usize);
    fn transform(&mut self, m: Affine);
    /// Abre los efectos de `st` (opacidad, mezcla, filtros, recorte) sobre la caja `r`, en px
    /// CSS. `false`: nada de dentro puede verse.
    fn effects(&mut self, st: &ComputedStyle, r: Rect) -> bool;
    /// La imagen de antes, con su origen en `dest`.
    fn snapshot(&mut self, list: &DisplayList, dest: Rect, id: u64);
    /// Las ordenes actuales del layout que dice `items`: sus indices, crecientes.
    fn live(&mut self, items: &[u32]);
}

/// Lo que mide una caja con `st`: lo que diga o, sin decirlo, `auto`.
fn size(st: &ComputedStyle, of: (f32, f32), auto: (f32, f32)) -> (f32, f32) {
    let used = |s: &Size, of: f32| match s {
        Size::Length(l) => Some(l.resolve_non_negative(of)),
        _ => None,
    };
    let (w, h) = (used(&st.layout.width, of.0), used(&st.layout.height, of.1));
    let ratio = |v: f32, by: f32, to: f32| if by > 0.0 { v * to / by } else { to };
    match (w, h) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, ratio(w, auto.0, auto.1)),
        (None, Some(h)) => (ratio(h, auto.1, auto.0), h),
        (None, None) => auto,
    }
}

fn level(st: &ComputedStyle) -> i32 {
    match st.layout.z_index {
        AutoInteger::Value(z) => z,
        AutoInteger::Auto => 0,
    }
}

fn shown(st: &ComputedStyle) -> bool {
    st.layout.display != Display::None && st.inherited.visibility == Visibility::Visible
}

/// Abre la caja de un pseudoelemento en el origen: su transformacion y sus efectos. `None` si no
/// se ve nada de ella.
fn open(s: &mut dyn Surface, st: &ComputedStyle, (w, h): (f32, f32), px: f32) -> Option<usize> {
    if st.layout.display == Display::None {
        return None;
    }
    let mark = s.mark();
    let r = Rect::new(0.0, 0.0, w, h);
    let m = box_transform(st, r);
    if m != Affine::IDENTITY {
        s.transform(Affine { e: m.e * px, f: m.f * px, ..m });
    }
    if !s.effects(st, r) {
        s.close(mark);
        return None;
    }
    Some(mark)
}

impl Transition {
    /// Lo que mide la imagen de `pseudo` (`::view-transition-old()` o `-new()`), en px CSS: lo que
    /// `getComputedStyle` da como `width` y `height`.
    pub(crate) fn image_size(&self, styles: &StyleEngine, root: NodeId, pseudo: PseudoElement) -> Option<(f32, f32)> {
        let (i, old) = match pseudo {
            PseudoElement::ViewTransitionOld(i) => (i, true),
            PseudoElement::ViewTransitionNew(i) => (i, false),
            _ => return None,
        };
        let group = self.groups.get(usize::from(i))?;
        let natural = match old {
            true => group.old.as_ref().map(|o| &o.place),
            false => group.new.as_ref().map(|n| &n.place),
        }?;
        let outer = styles.matched_pseudo_style(root, PseudoElement::ViewTransitionGroup(i))?;
        let at = group.place();
        let box_ = size(&outer, self.viewport, (at.width, at.height));
        Some(size(&*styles.matched_pseudo_style(root, pseudo)?, box_, (natural.width, natural.height)))
    }

    /// Pinta el arbol de `::view-transition` de `root` con los estilos calculados. `px` son los
    /// pixeles del dispositivo por px CSS.
    pub fn compose(&self, styles: &StyleEngine, root: NodeId, px: f32, s: &mut dyn Surface) {
        let style = |p| styles.pseudo_style(root, p);
        let Some(tree) = styles.matched_pseudo_style(root, PseudoElement::ViewTransition).or_else(|| style(PseudoElement::ViewTransition)) else {
            return self.compose_groups(styles, root, px, s);
        };
        if let Some(mark) = open(s, &tree, self.viewport, px) {
            self.compose_groups(styles, root, px, s);
            s.close(mark);
        }
    }

    fn compose_groups(&self, styles: &StyleEngine, root: NodeId, px: f32, s: &mut dyn Surface) {
        let mut order: Vec<(i32, u16, &Group, Rc<ComputedStyle>)> = (0u16..)
            .zip(self.groups.iter())
            .filter_map(|(i, g)| Some((0, i, g, styles.matched_pseudo_style(root, PseudoElement::ViewTransitionGroup(i))?)))
            .collect();
        for o in &mut order {
            o.0 = level(&o.3);
        }
        order.sort_by_key(|o| o.0);
        for (_, i, group, st) in order {
            let at = group.place();
            let box_ = size(&st, self.viewport, (at.width, at.height));
            let Some(mark) = open(s, &st, box_, px) else { continue };
            if let Some(pair) = styles.matched_pseudo_style(root, PseudoElement::ViewTransitionImagePair(i))
                && let Some(mark) = open(s, &pair, box_, px)
            {
                self.images(styles, root, (i, group, box_), px, s);
                s.close(mark);
            }
            s.close(mark);
        }
    }

    fn images(&self, styles: &StyleEngine, root: NodeId, (i, group, box_): (u16, &Group, (f32, f32)), px: f32, s: &mut dyn Surface) {
        let style = |p| styles.matched_pseudo_style(root, p);
        let old = group.old.as_ref().zip(style(PseudoElement::ViewTransitionOld(i)));
        let new = group.new.as_ref().zip(style(PseudoElement::ViewTransitionNew(i)));
        // La de antes, debajo; `z-index` cambia el orden.
        let old_on_top = matches!((&old, &new), (Some(o), Some(n)) if level(&o.1) > level(&n.1));
        for first in [!old_on_top, old_on_top] {
            if first {
                if let Some((shot, st)) = &old
                    && shown(st)
                {
                    let natural = (shot.place.width, shot.place.height);
                    let image = size(st, box_, natural);
                    if let Some(mark) = open(s, st, image, px) {
                        s.transform(scale(image, natural));
                        let m = shot.margin;
                        let dest = Rect::new(-m, -m, natural.0 * px + 2.0 * m, natural.1 * px + 2.0 * m);
                        s.snapshot(&shot.list, dest, shot.id);
                        s.close(mark);
                    }
                }
            } else if let Some((live, st)) = &new
                && shown(st)
            {
                let natural = (live.place.width, live.place.height);
                let image = size(st, box_, natural);
                let [a, b, c, d, e, f] = live.place.matrix;
                // Del viewport a la caja del elemento, y de ella a la de la imagen.
                if let Some(back) = (Affine { a, b, c, d, e: e * px, f: f * px }).inverse()
                    && let Some(mark) = open(s, st, image, px)
                {
                    s.transform(scale(image, natural).then_outer(back));
                    s.live(&live.items);
                    s.close(mark);
                }
            }
        }
    }
}

impl Group {
    /// Donde esta: donde esta ahora el elemento o, si ya no esta, donde estaba.
    fn place(&self) -> &Place {
        match (&self.new, &self.old) {
            (Some(n), _) => &n.place,
            (None, Some(o)) => &o.place,
            (None, None) => &Place::NONE,
        }
    }
}

fn scale(to: (f32, f32), from: (f32, f32)) -> Affine {
    let k = |to: f32, from: f32| if from > 0.0 { to / from } else { 1.0 };
    Affine { a: k(to.0, from.0), d: k(to.1, from.1), ..Affine::IDENTITY }
}
