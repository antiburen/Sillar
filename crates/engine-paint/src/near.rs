//! Lo lejano de una lista de pintado ya hecha: al grabarla otra vez, los tramos seguidos de fondos
//! y texto que no tocan lo que se graba se saltan enteros, sin mirar orden a orden.

use crate::{outsets, snap};
use sillar_css::ComputedStyle;
use sillar_gfx::Rect;
use sillar_layout::{Layout, PaintKind};
use std::rc::Rc;

/// Ordenes por tramo, como mucho.
const RUN: usize = 32;

/// Lo que ocupa una caja con sus sombras, con `r` ya en pixeles a `s` por px CSS.
pub fn reach(st: &ComputedStyle, r: Rect, s: f32) -> Rect {
    let o = outsets(st).map(|v| v * s);
    let mut out = r.union(&Rect::new(r.x - o[3], r.y - o[0], r.w + o[1] + o[3], r.h + o[0] + o[2]));
    for sh in st.effects.box_shadow.iter().filter(|sh| !sh.inset) {
        let e = (sh.blur * 1.5 + sh.spread.max(0.0) + 1.0) * s;
        out = out.union(&r.translate(sh.x * s, sh.y * s).inflate(e, e));
    }
    out
}

/// Primera orden, la siguiente a la ultima y lo que abarcan.
type Run = (usize, usize, Rect);

/// Los tramos de la lista que se grabo la ultima vez.
#[derive(Default)]
pub struct Near {
    /// [`Layout::paint_key`] y la escala de la lista.
    key: Option<((u64, u64), u32)>,
    runs: Option<Rc<[Run]>>,
}

/// Recorrido de los tramos al grabar.
#[derive(Default)]
pub struct Skipper {
    runs: Option<Rc<[Run]>>,
    next: usize,
    far: usize,
}

impl Near {
    /// Para grabar la lista de `layout` a escala `s`. Los tramos se miden la segunda vez que se
    /// graba la misma lista: tras cambiar de geometria no habria nada que ahorrar.
    pub fn skipper(&mut self, layout: &Layout, s: f32, usable: bool) -> Skipper {
        if !usable {
            return Skipper::default();
        }
        layout.paint();
        let key = Some((layout.paint_key(), s.to_bits()));
        if self.key != key {
            (self.key, self.runs) = (key, None);
            return Skipper::default();
        }
        let runs = self.runs.get_or_insert_with(|| measure(layout, s)).clone();
        Skipper { runs: Some(runs), next: 0, far: 0 }
    }

    pub fn bytes(&self) -> usize {
        self.runs.as_ref().map_or(0, |r| size_of_val(&r[..]))
    }
}

impl Skipper {
    /// La orden `at` esta en un tramo del que `visible` no deja ver nada. Se pregunta en orden.
    pub fn skips(&mut self, at: usize, visible: impl Fn(&Rect) -> bool) -> bool {
        if at < self.far {
            return true;
        }
        let Some(runs) = &self.runs else { return false };
        while runs.get(self.next).is_some_and(|r| r.0 < at) {
            self.next += 1;
        }
        match runs.get(self.next) {
            Some(&(start, end, area)) if start == at && !visible(&area) => {
                self.far = end;
                true
            }
            _ => false,
        }
    }
}

/// Los rectangulos son los que mira el pintor antes de descartar cada orden.
fn measure(layout: &Layout, s: f32) -> Rc<[Run]> {
    let mut runs: Vec<Run> = Vec::new();
    let mut open = false;
    for (at, i) in layout.paint().iter().enumerate() {
        let area = layout.paint_style(i).and_then(|st| match i.kind {
            PaintKind::Box { .. } | PaintKind::InlineBox { .. } => Some(reach(st, snap(s, i.rect), s)),
            PaintKind::Text => {
                let e = st.font.font_size.0 * s;
                Some(Rect::new(i.rect.x * s, i.rect.y * s, i.rect.w * s, i.rect.h * s).inflate(e, e))
            }
            _ => None,
        });
        match (area, runs.last_mut()) {
            (Some(a), Some(r)) if open && r.1 - r.0 < RUN => (r.1, r.2) = (at + 1, hull(r.2, a)),
            (Some(a), _) => runs.push((at, at + 1, a)),
            (None, _) => {}
        }
        open = area.is_some();
    }
    runs.into()
}

/// Como `Rect::union`, contando tambien los vacios: el pintor tambien los mira.
fn hull(a: Rect, b: Rect) -> Rect {
    Rect::from_ltrb(a.x.min(b.x), a.y.min(b.y), a.right().max(b.right()), a.bottom().max(b.bottom()))
}
