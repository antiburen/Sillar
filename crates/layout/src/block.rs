//! Flujo de bloque: margenes colapsados, flotados, `clear` y cajas con lineas.
//!
//! El colapso de margenes se resuelve antes de colocar: si un borde esta expuesto y que cajas
//! se atraviesan depende solo del estilo y del arbol, asi que basta una pasada.

use crate::classify::pct_height;
use crate::engine::{Engine, margins, padding, ratio_of, rtl, style_border};
use crate::float_index::{FloatIndex, SCAN_LIMIT};
use crate::float_shape::{FloatBoxes, FloatShape, shape_margin};
use crate::fragment::*;
use crate::geom::{Rect, Sides, snap};
use crate::limits::MAX_SHAPE_MASK_PIXELS;
use crate::lines::{LineArea, LineOut};
use crate::positioned::relative_offset;
use crate::tree::{Kind, NONE, Part, flag::*};
use sillar_css::ComputedStyle;
use sillar_css::values::*;
use std::cell::{Cell, OnceCell};
use std::rc::Rc;

/// Holgura al comparar alturas, menor que 1/64 px: absorbe el redondeo de las sumas.
const SLACK: f32 = 0.01;

/// Contexto de formato de bloque: los flotados colocados hasta ahora, en sus coordenadas.
#[derive(Default)]
pub(crate) struct Bfc {
    pub floats: Vec<FloatBox>,
    /// Para cada flotado, el borde inferior mas bajo hasta el. Permite parar pronto al buscar.
    deepest: Vec<f32>,
    /// El borde inferior mas bajo de cada lado (derecha, izquierda): lo que libra `clear` sin
    /// recorrer todos los flotados.
    lowest: [Option<f32>; 2],
    /// Las franjas de los flotados, desde que una consulta tiene que mirar muchos: ya no se recorren.
    index: OnceCell<Box<FloatIndex>>,
    /// Flotados y franjas que han mirado las consultas (`LayoutStats::float_steps`).
    steps: Cell<usize>,
    /// Ningun flotado puede quedar por encima de los anteriores.
    last_top: f32,
    /// Alguno tiene `shape-outside`.
    pub shaped: bool,
    /// El alto de linea del parrafo en curso: la franja en la que se miran las formas.
    pub tall: f32,
    /// Altura minima consultada. Con margenes negativos, el contenido de una caja puede subir
    /// por encima de ella y encontrarse con flotados que la caja no toca.
    reach: Cell<f32>,
    /// Lineas que aun admite `line-clamp`.
    pub clamp: Option<u32>,
    /// Donde acaba la ultima linea admitida; lo que sigue desborda la caja.
    pub clamped: Option<f32>,
}

impl Bfc {
    pub fn add(&mut self, f: FloatBox) {
        self.last_top = self.last_top.max(f.rect.y);
        let d = self.deepest.last().copied().unwrap_or(f32::MIN);
        self.deepest.push(d.max(f.rect.bottom()));
        let side = &mut self.lowest[usize::from(f.left)];
        *side = Some(side.map_or(f.rect.bottom(), |d| d.max(f.rect.bottom())));
        self.shaped |= f.shape.is_some();
        if let Some(index) = self.index.get_mut() {
            index.add(&f);
        }
        self.floats.push(f);
    }

    /// Flotados que llegan mas abajo de `y`.
    fn below(&self, y: f32) -> impl Iterator<Item = &FloatBox> {
        let y = y + SLACK;
        let reaching = self.floats.iter().zip(&self.deepest).rev().take_while(move |(_, d)| **d > y);
        reaching.inspect(|_| self.count(1)).map(|(f, _)| f).filter(move |f| f.rect.bottom() > y)
    }

    fn count(&self, steps: usize) {
        self.steps.set(self.steps.get() + steps);
    }

    /// Tras un recorrido que empezo con `before` pasos: si ha sido largo, las siguientes van por el indice.
    fn index_if_long(&self, before: usize) {
        if self.steps.get() - before > SCAN_LIMIT {
            self.index.get_or_init(|| Box::new(FloatIndex::new(&self.floats)));
        }
    }

    #[cfg(test)]
    pub fn indexed(&self) -> bool {
        self.index.get().is_some()
    }

    fn touch(&self, y: f32) {
        self.reach.set(self.reach.get().min(y));
    }

    pub fn busy_below(&self, y: f32) -> bool {
        let y = y + SLACK;
        self.deepest.last().is_some_and(|d| *d > y) || (!self.floats.is_empty() && self.last_top > y)
    }

    /// Hueco entre flotados en la franja `[y, y + h)`, dentro de `[l, r]`.
    pub fn band(&self, y: f32, h: f32, l: f32, r: f32) -> (f32, f32) {
        self.touch(y);
        if let Some(index) = self.index.get() {
            let mut seen = 0;
            let band = index.band(y + SLACK, y + h.max(0.02), l, r, &mut seen);
            self.count(seen);
            if let Some(band) = band {
                return band;
            }
        }
        let (mut a, mut b) = (l, r);
        let before = self.steps.get();
        for f in self.below(y) {
            if f.rect.y >= y + h.max(0.02) || f.rect.h <= 0.0 {
                continue;
            }
            if f.left { a = a.max(f.rect.right()) } else { b = b.min(f.rect.x) }
        }
        self.index_if_long(before);
        (a, b)
    }

    /// El hueco de una linea: como [`Bfc::band`], pero junto a un flotado con forma cuenta donde
    /// llega esta, en una franja del alto de la linea (`tall` como poco).
    pub fn line_band(&self, y: f32, h: f32, l: f32, r: f32) -> (f32, f32) {
        if !self.shaped {
            return self.band(y, h, l, r);
        }
        self.touch(y);
        let (mut a, mut b) = (l, r);
        for f in self.below(y) {
            let h = if f.shape.is_some() { h.max(self.tall) } else { h };
            if f.rect.y >= y + h.max(0.02) || f.rect.h <= 0.0 {
                continue;
            }
            let (from, to) = match &f.shape {
                None => (f.rect.x, f.rect.right()),
                Some(s) => match s.extent(y - f.rect.y, y - f.rect.y + h.max(0.02)) {
                    Some((lo, hi)) => (snap(f.rect.x + lo), snap(f.rect.x + hi)),
                    None => continue,
                },
            };
            if f.left { a = a.max(to) } else { b = b.min(from) }
        }
        (a, b)
    }

    /// Donde vuelve a probar una linea que no cabe: junto a una forma el hueco puede abrirse antes
    /// de que acabe el flotado, asi que baja de pixel en pixel (o a saltos, si es muy alto).
    pub fn next_line_edge(&self, y: f32) -> Option<f32> {
        let edge = self.next_edge(y)?;
        if !self.shaped || !self.below(y).any(|f| f.shape.is_some()) {
            return Some(edge);
        }
        Some(edge.min(y + ((edge - y) / 512.0).max(1.0)))
    }

    /// Siguiente altura en la que termina algun flotado.
    pub fn next_edge(&self, y: f32) -> Option<f32> {
        if let Some(index) = self.index.get() {
            self.count(1);
            return index.next_bottom(y + SLACK);
        }
        let before = self.steps.get();
        let edge = self.below(y).map(|f| f.rect.bottom()).reduce(f32::min);
        self.index_if_long(before);
        edge
    }

    fn place(&mut self, size: (f32, f32), left: bool, shape: Option<Rc<FloatShape>>, (y, l, r): (f32, f32, f32)) -> (f32, f32) {
        let (w, h) = size;
        let mut y = y;
        self.touch(y);
        if !self.floats.is_empty() {
            y = y.max(self.last_top);
        }
        let (a, b) = loop {
            let (a, b) = self.band(y, h.min(1.0), l, r);
            if w <= b - a + 0.012 || (a <= l && b >= r) {
                break (a, b);
            }
            match self.next_edge(y) {
                Some(n) => y = n,
                None => break (l, r),
            }
        };
        let x = if left { a } else { b - w };
        self.add(FloatBox { rect: Rect::new(x, y, w, h.max(0.0)), left, shape });
        (x, y)
    }

    /// Altura a partir de la que no quedan flotados de los lados indicados.
    fn clearance(&self, clear: Clear, rtl: bool) -> Option<f32> {
        let (left, right) = match clear {
            Clear::None => return None,
            Clear::Both => (true, true),
            Clear::Left => (true, false),
            Clear::Right => (false, true),
            Clear::InlineStart => (!rtl, rtl),
            Clear::InlineEnd => (rtl, !rtl),
        };
        if left && right {
            return self.deepest.last().copied();
        }
        self.lowest[usize::from(left)]
    }

    /// Cuenta para `line-clamp` una linea que acaba en `bottom`.
    pub fn count_line(&mut self, bottom: f32) {
        if let Some(n) = &mut self.clamp {
            if *n == 1 {
                self.clamped = Some(bottom);
            }
            *n = n.saturating_sub(1);
        }
    }
}

/// Zona de contenido en la que se coloca el flujo, en coordenadas de la caja de borde.
#[derive(Clone, Copy)]
struct Area {
    x: f32,
    y: f32,
    w: f32,
    cb_h: Option<f32>,
    origin: (f32, f32),
    collapse_top: bool,
}

#[derive(Default)]
struct Flow {
    out: LineOut,
    y: f32,
    strut: Strut,
    /// Aun no hay nada: los margenes de los hijos ya se contaron fuera.
    at_top: bool,
    marker: Option<u32>,
}

fn is_left(st: &ComputedStyle, cb_rtl: bool) -> bool {
    match st.layout.float {
        Float::Right => false,
        Float::InlineStart => !cb_rtl,
        Float::InlineEnd => cb_rtl,
        _ => true,
    }
}

/// Donde pone `justify-self` (o el `justify-items` de su contenedor) a una caja de bloque, en
/// lados fisicos (`Start` es el izquierdo). `None` si no lo dice: llena o sigue sus margenes.
fn justified(st: &ComputedStyle, pst: &ComputedStyle) -> Option<(Edge, Align)> {
    let a = st.flex.justify_self;
    let a = if a.kind == AlignKind::Auto { pst.flex.justify_items } else { a };
    let side = |flip: bool| if flip { Edge::End } else { Edge::Start };
    let edge = match a.kind {
        AlignKind::Auto | AlignKind::Normal | AlignKind::Stretch => return None,
        AlignKind::Center | AlignKind::AnchorCenter => Edge::Center,
        AlignKind::End | AlignKind::FlexEnd => side(!rtl(pst)),
        AlignKind::SelfStart | AlignKind::Baseline => side(rtl(st)),
        AlignKind::SelfEnd | AlignKind::LastBaseline => side(!rtl(st)),
        AlignKind::Left => Edge::Start,
        AlignKind::Right => Edge::End,
        _ => side(rtl(pst)),
    };
    Some((edge, a))
}

/// Cuanto baja `align-content` el contenido de un bloque al que le sobra (o falta) `free` de alto
/// (css-align-3, 5.1.1). Las distribuciones y las lineas base dan su alternativa.
fn content_shift(a: Align, free: f32, scrolls: bool) -> f32 {
    let (kind, safe) = match a.kind {
        AlignKind::Baseline => (AlignKind::Start, true),
        AlignKind::LastBaseline => (AlignKind::End, true),
        AlignKind::SpaceAround | AlignKind::SpaceEvenly => (AlignKind::Center, true),
        k => (k, a.safe),
    };
    // Lo que desborda por arriba un contenedor con desplazamiento no se alcanzaria.
    if free < 0.0 && (safe || scrolls && !a.forced) {
        return 0.0;
    }
    match kind {
        AlignKind::Center => snap(free / 2.0),
        AlignKind::End | AlignKind::FlexEnd => free,
        _ => 0.0,
    }
}

impl Engine<'_> {
    pub fn block(&mut self, b: u32, cs: &Constraint) -> Frag {
        let x = self.t.b(b);
        if x.is(MULTICOL) {
            return self.multicol(b, cs);
        }
        let st = x.style().clone();
        let o = self.overflow(b);
        let bar = self.bar_of(&st);
        let mut gutter = Self::initial_gutter(&st, o, bar);
        loop {
            let f = self.block_in(b, cs, None, gutter);
            let next = self.scrollbars(&f, o, bar, gutter);
            if next == gutter {
                return f;
            }
            gutter = next;
        }
    }

    /// Barras que necesita una caja con `overflow: auto` a la vista de su contenido.
    pub fn scrollbars(&self, f: &Frag, o: (Overflow, Overflow), bar: f32, now: (f32, f32)) -> (f32, f32) {
        if self.spent() || bar == 0.0 || (o.0 != Overflow::Auto && o.1 != Overflow::Auto) {
            return now;
        }
        let p = f.padding_box();
        let mut g = now;
        // Solo cuenta lo que sobresale por el lado al que se puede llegar desplazando.
        let (from_right, from_bottom) = if f.bx == NONE {
            (false, false)
        } else {
            let x = self.t.b(f.bx);
            crate::flex::scroll_reversed(x.kind, x.style())
        };
        if o.1 == Overflow::Auto {
            let out = if from_bottom { f.overflow.y < p.y - 0.05 } else { f.overflow.bottom() > p.bottom() + 0.05 };
            if out {
                g.0 = bar;
            }
        }
        let out = if from_right { f.overflow.x < p.x - 0.05 } else { f.overflow.right() > p.right() + 0.05 };
        if o.0 == Overflow::Auto && out {
            g.1 = bar;
        }
        g
    }

    /// Quirks 3.7: un `<body>` en flujo y de alto automatico llena a `<html>`.
    fn fills_html(&self, b: u32) -> bool {
        let x = self.t.b(b);
        self.quirks && self.t.body == Some(b) && !x.is(FLOAT | OOF | INLINE_LEVEL | ITEM) && x.style().layout.height == Size::Auto
    }

    /// Alto de borde minimo de ese `<body>`; `cb_h` es el que le ofrece `<html>`.
    pub fn body_fill(&self, b: u32, cs: &Constraint) -> Option<f32> {
        if cs.h.is_some() || !self.fills_html(b) {
            return None;
        }
        Some((cs.cb_h? - margins(self.t.b(b).style(), cs.cb_w).used().ver()).max(0.0))
    }

    /// Alto de borde impuesto o especificado.
    pub fn spec_height(&self, b: u32, cs: &Constraint) -> Option<f32> {
        cs.h.or_else(|| self.definite_height(b, cs.cb_w, cs.cb_h))
    }

    pub fn block_in(&mut self, b: u32, cs: &Constraint, parent: Option<(&mut Bfc, f32, f32)>, gutter: (f32, f32)) -> Frag {
        let st = self.st(b);
        let x = self.t.b(b);
        let (flags, is_root) = (x.flags, parent.is_none());
        let (bd, pd) = (self.border(b), padding(&st, cs.cb_w));
        let e = bd + pd;
        let w = cs.w.max(e.hor());
        let spec = self.spec_height(b, cs);
        // Vacia y atravesable (8.3.1) solo si su alto con porcentaje no resulta definido aqui.
        let flags = if flags & EMPTY != 0 && !self.collapses_now(b, cs.cb_w, cs.cb_h) { flags & !EMPTY } else { flags };
        let inner_h = |h: f32| (h - e.ver() - gutter.1).max(0.0);
        let definite = if cs.soft { self.definite_height(b, cs.cb_w, cs.cb_h) } else { spec };
        let by_ratio = match (spec, ratio_of(&st)) {
            (None, Some(r)) => Some(self.ratio_height(b, &st, w, r, cs.cb_w)),
            _ => None,
        };
        let fill = self.body_fill(b, cs);
        let cb_h = match definite.or(by_ratio) {
            Some(h) => Some(inner_h(h)),
            None if fill.is_some() => fill.map(inner_h),
            None if self.quirks && flags & CELL == 0 => cs.cb_h,
            None => None,
        };
        let mut own = Bfc::default();
        if flags & CLAMP != 0
            && let AutoInteger::Value(n) = st.misc.line_clamp
        {
            own.clamp = Some(n.max(1) as u32);
        }
        let (bfc, ox, oy) = parent.unwrap_or((&mut own, 0.0, 0.0));
        let mut area = Area { x: e.l, y: e.t, w: (w - e.hor() - gutter.0).max(0.0), cb_h, origin: (ox, oy), collapse_top: !is_root && e.t == 0.0 };
        let mut flow = Flow { at_top: area.collapse_top, ..Flow::default() };
        if flags & FIELDSET != 0 {
            self.legend(b, &mut area, &mut flow);
        }
        flow.y = area.y;
        if st.layout.content_visibility != ContentVisibility::Hidden {
            self.flow(b, &st, &area, bfc, &mut flow);
        }
        let collapse_bottom = !is_root && e.b == 0.0 && spec.is_none() && by_ratio.is_none() && flags & EMPTY == 0;
        let mut end = Strut::default();
        if flags & EMPTY == 0 {
            if collapse_bottom {
                end = flow.strut;
            } else if !flow.at_top {
                flow.y += flow.strut.sum();
            }
        }
        if is_root && let Some(d) = bfc.deepest.last() {
            flow.y = flow.y.max(*d);
        }
        if is_root && let Some(y) = bfc.clamped {
            flow.y = y;
        }
        // Ya no se consulta mas el contexto propio (el de una caja que comparte el de fuera esta sin usar).
        self.stats.float_steps += own.steps.get();
        if let Some(h) = self.contained_height(b) {
            flow.y = area.y + h;
        }
        let auto_h = flow.y.max(area.y) + e.b + gutter.1;
        let h = match (cs.h, spec, by_ratio) {
            (Some(h), _, _) => h.max(e.ver()),
            // En una celda `height` es un minimo: el contenido no la desborda (CSS 2.1, 17.5.3).
            (_, Some(h), _) if flags & CELL != 0 => h.max(auto_h),
            (_, Some(h), _) => h,
            (_, _, Some(r)) => {
                let free = st.layout.min_height == Size::Auto && !self.scrolls(b);
                self.clamp_height(b, if free { r.max(auto_h) } else { r }, cs.cb_w, cs.cb_h)
            }
            _ => {
                // Los margenes de los hijos que salen por el `<body>` tambien ocupan sitio.
                let fill = fill.map_or(0.0, |fill| {
                    let m = margins(&st, cs.cb_w).used();
                    let (mut top, mut bottom) = (Strut::default(), end);
                    self.top_strut(b, cs.cb_w, false, &mut top);
                    bottom.add(m.b);
                    fill - (top.sum() - m.t) - (bottom.sum() - m.b)
                });
                let natural = self.calc_auto_height(b, cs, auto_h.max(fill));
                self.clamp_height(b, natural, cs.cb_w, cs.cb_h)
            }
        };
        let h = if cs.h.is_none() { self.calc_height_limits(b, cs, h, auto_h) } else { h };
        if h != auto_h && collapse_bottom {
            end = Strut::default();
        }

        let mut f = Frag::new(b, w, h);
        (f.border, f.padding, f.gutter) = (bd, pd, gutter);
        let out = std::mem::take(&mut flow.out);
        (f.first, f.last) = (out.first.unwrap_or(f32::NAN), out.last.unwrap_or(f32::NAN));
        let mut kids = out.kids;
        if let Some(m) = flow.marker {
            kids.push(self.place_marker(m, &st, &area, &mut f));
        }
        f.kids = kids.into();
        if !out.lines.is_empty() {
            f.lines = Some(Box::new(Lines { lines: out.lines.into(), items: out.items.into() }));
        }
        let mut oofs = out.oofs;
        let align = st.flex.align_content;
        let aligned = align.kind != AlignKind::Normal && flags & FIELDSET == 0;
        if aligned && (flags & CELL == 0 || cs.h.is_some() && align.kind != AlignKind::Baseline) {
            let dy = content_shift(align, h - auto_h, self.scrolls(b));
            shift_content(&mut f, &mut oofs, dy);
        } else if flags & BUTTON != 0 && h > auto_h {
            shift_content(&mut f, &mut oofs, ((h - auto_h) / 2.0).floor());
        }
        // En una celda, `align-content` manda sobre `vertical-align`.
        if flags & CELL != 0 && cs.h.is_some() && (!aligned || align.kind == AlignKind::Baseline) {
            let dy = match st.layout.vertical_align {
                _ if aligned => cs.shift,
                VerticalAlign::Top => 0.0,
                VerticalAlign::Middle => (h - auto_h).max(0.0) / 2.0,
                VerticalAlign::Bottom => (h - auto_h).max(0.0),
                _ => cs.shift,
            };
            shift_content(&mut f, &mut oofs, dy);
        }
        self.finish_block(b, f, oofs, end, (pd, bd))
    }

    /// Coloca los absolutos pendientes y calcula el desbordamiento.
    fn finish_block(&mut self, b: u32, mut f: Frag, oofs: Vec<Oof>, end: Strut, edges: (Sides, Sides)) -> Frag {
        self.finish_overflow(&mut f);
        if self.scrolls(b) {
            self.scroll_padding(&mut f, edges.0);
        }
        let rest = self.resolve_oofs(b, &mut f, oofs);
        if !rest.is_empty() || end != Strut::default() {
            let e = f.extra.get_or_insert_with(Default::default);
            (e.oofs, e.end) = (rest, end);
        }
        f
    }

    /// El relleno forma parte del area desplazable, alrededor de las cajas de margen de lo que va
    /// en flujo, con los margenes negativos restando (CSS Overflow 3, 2.2). Los bordes de borde
    /// siguen contando por su cuenta en [`Self::finish_overflow`].
    pub fn scroll_padding(&self, f: &mut Frag, pd: Sides) {
        f.overflow = self.padded_overflow(f, f.overflow, pd);
    }

    /// `overflow` con el relleno de la caja con desplazamiento `f`.
    pub fn padded_overflow(&self, f: &Frag, overflow: Rect, pd: Sides) -> Rect {
        let mut r = Rect::new(f.border.l + pd.l, f.border.t + pd.t, 0.0, 0.0);
        let mut any = false;
        for k in &f.kids {
            let c = self.f.get(k.frag);
            if self.t.b(c.bx).is(OOF) {
                continue;
            }
            let m = margins(self.t.b(c.bx).style(), 0.0).used();
            // Una caja vacia cuyos margenes se atraviesan ya los dejo en la posicion de la siguiente
            // (o en el alto del padre): sumar los verticales los contaria dos veces.
            let (mt, mb) = if c.h == 0.0 && self.t.b(c.bx).is(EMPTY) { (0.0, 0.0) } else { (m.t, m.b) };
            // La caja de margen es la de antes del desplazamiento de `position: relative`; la
            // desplazada ya cuenta por su borde.
            let (dx, dy) = crate::positioned::relative_offset(self.t.b(c.bx).style(), f.w - f.border.hor() - pd.hor(), None);
            r = r.union(Rect::new(k.x - dx - m.l, k.y - dy - mt, (c.w + m.l + m.r).max(0.0), (c.h + mt + mb).max(0.0)));
            any = true;
        }
        for l in f.lines.iter().flat_map(|l| &l.lines) {
            r = r.union(l.rect);
            any = true;
        }
        if any {
            (r.x, r.w) = (r.x - pd.l, r.w + pd.l + pd.r);
            (r.y, r.h) = (r.y - pd.t, r.h + pd.t + pd.b);
            // Si junto al area de relleno sigue sin ancho o sin alto, no cuenta, como en Chrome.
            let all = overflow.union(r);
            if all.w > 0.0 && all.h > 0.0 {
                return all;
            }
        }
        overflow
    }

    /// `<legend>` sobre el borde superior de un `<fieldset>`.
    fn legend(&mut self, b: u32, area: &mut Area, flow: &mut Flow) {
        let kids = self.t.b(b).flow.clone();
        let first = kids.iter().copied().find(|&c| self.t.b(c).is(LEGEND));
        let Some(l) = first else { return };
        let st = self.st(l);
        let m = margins(&st, area.w).used();
        // Los porcentajes de la leyenda salen del alto del `<fieldset>`, como en Chrome.
        let w = self.used_width(l, (area.w - m.hor()).max(0.0), true, (area.w, area.cb_h));
        let f = self.layout(l, &Constraint::new(w, area.w, area.cb_h));
        let h = self.f.get(f).h;
        let bt = self.border(b).t;
        let free = area.w - w - m.hor();
        let x = match st.flex.justify_self.kind {
            AlignKind::Center => free / 2.0,
            AlignKind::Right | AlignKind::End | AlignKind::FlexEnd => free,
            _ if rtl(self.t.b(b).style()) => free,
            _ => 0.0,
        };
        let y = ((bt - h) / 2.0).max(0.0);
        flow.out.kids.push(Link { frag: f, x: area.x + m.l + x, y });
        // Lo que la leyenda sobresale del borde se lo quita al contenido.
        let over = (h + m.b - bt).max(0.0);
        area.y += over;
        area.cb_h = area.cb_h.map(|h| (h - over).max(0.0));
    }

    fn place_marker(&mut self, m: u32, st: &ComputedStyle, a: &Area, f: &mut Frag) -> Link {
        let w = self.min_max(m).1;
        let frag = self.layout(m, &Constraint::new(w, a.w, None));
        let symbol = self.t.b(m).kind == Kind::Symbol;
        let info = self.font(st);
        let gap = if symbol { (info.ascent * 2.0 / 3.0).floor() + 7.0 } else { w };
        let x = if rtl(st) { a.x + a.w + gap - w } else { a.x - gap };
        let mf = self.f.get(frag);
        let base = if mf.first.is_nan() { mf.h } else { mf.first };
        if f.first.is_nan() {
            // Sin lineas, la vineta da alto al elemento.
            let (asc, desc) = info.strut();
            if f.h < a.y + asc + desc && self.t.b(f.bx).style().layout.height == Size::Auto {
                f.h += a.y + asc + desc - f.h;
            }
            return Link { frag, x, y: a.y + asc - base };
        }
        Link { frag, x, y: f.first - base }
    }

    /// Coloca el contenido en flujo de `b`.
    fn flow(&mut self, b: u32, st: &Rc<ComputedStyle>, a: &Area, bfc: &mut Bfc, f: &mut Flow) {
        if self.t.b(b).is(IFC) {
            let la = LineArea { x: a.x, y: a.y, w: a.w, cb_h: a.cb_h, origin: a.origin };
            let kids = std::mem::take(&mut f.out.kids);
            let mut out = self.lines(b, &la, bfc);
            out.kids.splice(0..0, kids);
            if out.bottom > a.y || !out.lines.is_empty() {
                f.at_top = false;
            }
            f.y = out.bottom;
            f.out = out;
        }
        let (ox, oy) = a.origin;
        for i in 0..self.t.b(b).flow.len() {
            let c = self.t.b(b).flow[i];
            let x = self.t.b(c);
            if x.is(MARKER_OUT) {
                f.marker = Some(c);
                continue;
            }
            if x.is(LEGEND) && self.t.b(b).is(FIELDSET) && f.out.kids.first().is_some_and(|k| self.f.get(k.frag).bx == c) {
                continue;
            }
            let top = f.y + if f.at_top { 0.0 } else { f.strut.sum() };
            if x.is(OOF) {
                let r = rtl(st);
                // Una caja que era en linea iria en una linea vacia: su posicion estatica es
                // donde `text-align` empezaria esa linea (el centro con `center`), como en Chrome.
                let inline = x.part == Part::Element && x.style().original_display.is_inline_level();
                let start = if inline {
                    self.empty_line_start(b, a.x, a.w, r)
                } else if r {
                    a.x + a.w
                } else {
                    a.x
                };
                // Con `justify-self` se alinea en el ancho del contenido del padre.
                let (x, ax) = match justified(x.style(), st) {
                    Some((Edge::Start, _)) => (a.x, Edge::Start),
                    Some((Edge::Center, _)) => (a.x + a.w / 2.0, Edge::Center),
                    Some((Edge::End, _)) => (a.x + a.w, Edge::End),
                    None => (start, if r { Edge::End } else { Edge::Start }),
                };
                f.out.oofs.push(Oof { bx: c, x, y: top, ax, ay: Edge::Start });
                continue;
            }
            if x.is(FLOAT) {
                let span = (ox + a.x, ox + a.x + a.w, oy + top);
                let l = self.place_float(c, bfc, span, (a.w, a.cb_h));
                let l = Link { x: l.x - ox, y: l.y - oy, ..l };
                f.out.oofs.extend(self.lifted_oofs(&l));
                f.out.kids.push(l);
                continue;
            }
            self.flow_block(c, st, a, bfc, f);
        }
    }

    /// Coloca un hijo de bloque en flujo.
    fn flow_block(&mut self, c: u32, pst: &ComputedStyle, a: &Area, bfc: &mut Bfc, f: &mut Flow) {
        // En quirks, los porcentajes de los hijos de `<html>` salen de lo que este ofrece, no de lo
        // que acabe midiendo con ellos.
        let offered;
        let a = if self.quirks && self.t.b(c).host == self.t.root {
            offered = Area { cb_h: Some(self.root_fill), ..*a };
            &offered
        } else {
            a
        };
        let st = self.st(c);
        let x = self.t.b(c);
        let (is_bfc, empty) = (x.is(BFC), x.is(EMPTY) && !x.is(BFC) && self.collapses_now(c, a.w, a.cb_h));
        let (ox, oy) = a.origin;
        let m = margins(&st, a.w);
        let mut top = Strut::default();
        let mut place = 0.0;
        if !f.at_top {
            top = f.strut;
            // Solo cuentan los flotados que llegan hasta aqui, los mismos que impiden
            // reutilizar medidas.
            let floats = bfc.busy_below(oy + f.y);
            if empty {
                // Se atraviesa: todos sus margenes siguen hacia abajo, pero su borde superior va
                // donde iria si tuviera borde inferior, sin su margen de abajo (8.3.1).
                let mut at = f.strut;
                self.top_strut(c, a.w, floats, &mut at);
                place = at.sum();
                self.empty_strut(c, a.w, &mut top);
            } else {
                self.top_strut(c, a.w, floats, &mut top);
                place = top.sum();
            }
        }
        let mut y = f.y + place;
        bfc.touch(oy + y.min(f.y));
        let mut cleared = false;
        if st.layout.clear != Clear::None
            && let Some(d) = bfc.clearance(st.layout.clear, rtl(pst))
            && d - oy > y
        {
            y = d - oy;
            cleared = true;
        }
        let used = m.used();
        let fill = (a.w - used.hor()).max(0.0);
        let cs = (a.w, a.cb_h);
        let (id, cx);
        if is_bfc {
            (id, cx, y) = self.flow_root(c, &st, a, (bfc, y), m);
        } else {
            let fit = justified(&st, pst).is_some();
            let w = self.used_width(c, fill, fit, cs);
            cx = a.x + self.block_x(c, &m, a.w, w);
            let con = Constraint::new(w, a.w, a.cb_h);
            id = self.flow_child(c, &con, bfc, ox + cx, oy + y);
        }
        let rel = self.relative_shift(c, (a.w, a.cb_h));
        let frag = self.f.get(id);
        let (h, first, last) = (frag.h, frag.first, frag.last);
        let end = frag.extra.as_ref().map_or(Strut::default(), |e| e.end);
        let link = Link { frag: id, x: cx + rel.0, y: y + rel.1 };
        f.out.oofs.extend(self.lifted_oofs(&link));
        f.out.kids.push(link);
        if !first.is_nan() {
            f.out.first.get_or_insert(y + first);
        }
        // Una tabla no da la ultima linea base, la que usa `inline-block`.
        if !last.is_nan() && self.t.b(c).kind != Kind::Table {
            f.out.last = Some(y + last);
        }
        if empty {
            if cleared {
                (f.y, f.at_top, f.strut) = (y, false, Strut::default());
                f.strut.add(used.b);
            } else if !f.at_top {
                f.strut = top;
            }
            return;
        }
        (f.y, f.at_top, f.strut) = (y + h, false, end);
        f.strut.add(used.b);
    }

    /// Posicion horizontal de un hijo de ancho `w`, con sus margenes automaticos resueltos.
    fn block_x(&self, c: u32, m: &crate::engine::Margins, cb_w: f32, w: f32) -> f32 {
        let host = self.t.b(c).host;
        let pst = self.t.b(host).style();
        let u = m.used();
        let free = cb_w - w - u.hor();
        // Los margenes `auto` se quedan con lo que sobra antes que `justify-self`.
        if let (Some(l), Some(_)) = (m.l, m.r)
            && let Some((edge, a)) = justified(self.t.b(c).style(), pst)
        {
            let edge = if a.safe && free < 0.0 { if rtl(pst) { Edge::End } else { Edge::Start } } else { edge };
            return l + match edge {
                Edge::Start => 0.0,
                Edge::Center => snap(free / 2.0),
                Edge::End => free,
            };
        }
        match (m.l, m.r) {
            (None, None) if free > 0.0 => (free / 2.0).max(0.0),
            (None, Some(_)) if free > 0.0 => free,
            (Some(l), None) if free > 0.0 || !rtl(pst) => l,
            (None, _) if !rtl(pst) => 0.0,
            _ => {
                let off = match self.text_align(host) {
                    TextAlign::WebkitCenter => (free / 2.0).max(0.0),
                    TextAlign::WebkitRight => free.max(0.0),
                    TextAlign::WebkitLeft => 0.0,
                    _ if rtl(pst) => free,
                    _ => 0.0,
                };
                u.l + off
            }
        }
    }

    /// Hijo con contexto propio: se coloca al lado de los flotados, no debajo.
    fn flow_root(&mut self, c: u32, st: &ComputedStyle, a: &Area, at: (&mut Bfc, f32), m: crate::engine::Margins) -> (u32, f32, f32) {
        let (bfc, mut y) = at;
        let (ox, oy) = a.origin;
        let (l0, r0) = (ox + a.x, ox + a.x + a.w);
        let u = m.used();
        let replaced = self.t.b(c).kind == Kind::Replaced;
        let fit = self.t.b(c).is(FIT | FLIPPED) || justified(st, self.t.b(self.t.b(c).host).style()).is_some();
        loop {
            let (l, r) = bfc.band(oy + y, 1.0, l0, r0);
            let free = l <= l0 && r >= r0;
            // Los margenes pueden quedar bajo los flotados; la caja de borde, no.
            let (ml, mr) = if free { (u.l, u.r) } else { (u.l.max(l - l0) - (l - l0), u.r.max(r0 - r) - (r0 - r)) };
            let avail = (r - l - ml - mr).max(0.0);
            let w = if replaced { self.replaced_size(c, a.w, a.cb_h, avail).0 } else { self.used_width(c, avail, fit, (a.w, a.cb_h)) };
            let id = self.layout(c, &Constraint::new(w, a.w, a.cb_h));
            let w = self.f.get(id).w;
            if !free
                && w > avail + 0.05
                && let Some(n) = bfc.next_edge(oy + y)
            {
                y = n - oy;
                continue;
            }
            let x = if free {
                a.x + self.block_x(c, &m, a.w, w)
            } else {
                let auto = crate::engine::Margins { l: m.l.map(|_| ml), r: m.r.map(|_| mr), ..m };
                l - ox + self.block_x(c, &auto, r - l, w)
            };
            return (id, x, y);
        }
    }

    /// Hijo que comparte el contexto de formato. La medida solo se reutiliza si no hay
    /// flotados anteriores que le alcancen.
    fn flow_child(&mut self, c: u32, cs: &Constraint, bfc: &mut Bfc, x: f32, y: f32) -> u32 {
        let cached = self.t.b(c).cache.as_ref().and_then(|k| k.get(cs));
        let above = |e: &Self, f: u32| e.f.get(f).extra.as_ref().map_or(0.0, |e| e.reach);
        if let Some(f) = cached
            && bfc.clamp.is_none()
            && !bfc.busy_below(y - above(self, f))
        {
            self.stats.reused += 1;
            bfc.touch(y - above(self, f));
            if let Some(e) = &self.f.get(f).extra {
                for b in &e.floats {
                    bfc.add(FloatBox { rect: b.rect.shift(x, y), ..b.clone() });
                }
            }
            return f;
        }
        self.stats.laid_out += 1;
        let n = bfc.floats.len();
        let (deepest, last_top) = (bfc.deepest.last().copied(), bfc.last_top);
        let outer = bfc.reach.replace(y);
        let mut f = self.block_in(c, cs, Some((bfc, x, y)), (0.0, 0.0));
        let top = bfc.reach.get();
        bfc.touch(outer);
        let clean = bfc.clamp.is_none() && deepest.is_none_or(|d| d.max(last_top) <= top + SLACK);
        if top < y {
            f.extra.get_or_insert_with(Default::default).reach = y - top;
        }
        if bfc.floats.len() > n {
            let own = bfc.floats[n..].iter();
            f.extra.get_or_insert_with(Default::default).floats = own.map(|b| FloatBox { rect: b.rect.shift(-x, -y), ..b.clone() }).collect();
        }
        if clean {
            self.remember(c, cs, f)
        } else {
            (f.w, f.h) = (snap(f.w), snap(f.h));
            self.f.add(f)
        }
    }

    /// Margenes superiores que se juntan con el de `b`: el suyo y los de sus primeros hijos.
    fn top_strut(&mut self, b: u32, cb_w: f32, floats: bool, s: &mut Strut) {
        let (mut b, mut cb_w, mut floats) = (b, cb_w, floats);
        loop {
            let st = self.st(b);
            s.add(margins(&st, cb_w).used().t);
            let x = self.t.b(b);
            if x.is(BFC | IFC) || x.kind != Kind::Block || self.edges(b, cb_w).t != 0.0 {
                return;
            }
            let n = x.flow.len();
            if n == 0 {
                return;
            }
            let m = margins(&st, cb_w).used();
            let width = self.used_width(b, (cb_w - m.hor()).max(0.0), false, (cb_w, None));
            let inner = (width - self.edges(b, cb_w).hor()).max(0.0);
            let mut next = None;
            for i in 0..n {
                let c = self.t.b(b).flow[i];
                let x = self.t.b(c);
                if x.is(OOF | MARKER_OUT) {
                    continue;
                }
                if x.is(FLOAT) {
                    floats = true;
                    continue;
                }
                if floats && x.style().layout.clear != Clear::None {
                    return;
                }
                // Sin el alto del contenedor a mano, un porcentaje no se da por `auto`.
                if x.is(EMPTY) && !x.is(BFC) && !pct_height(x.style()) {
                    self.empty_strut(c, inner, s);
                    continue;
                }
                next = Some(c);
                break;
            }
            match next {
                Some(c) => (b, cb_w) = (c, inner),
                None => return,
            }
        }
    }

    /// Una caja marcada vacia sigue siendolo con este bloque contenedor: el alto usado que dan su
    /// `height`, `max-height` y `min-height` es cero (10.5: un porcentaje de un alto sin definir
    /// cuenta como `auto`, `none` o `0`).
    fn collapses_now(&self, b: u32, cb_w: f32, cb_h: Option<f32>) -> bool {
        let l = &self.t.b(b).style().layout;
        let value = |s: &Size| self.height_value(b, s, cb_w, cb_h);
        let capped = value(&l.height).map(|h| value(&l.max_height).map_or(h, |max| h.min(max)));
        capped.is_none_or(|h| h <= 0.0) && value(&l.min_height).is_none_or(|h| h <= 0.0) && !self.fills_html(b)
    }

    /// Todos los margenes de una caja que se atraviesa.
    fn empty_strut(&self, b: u32, cb_w: f32, s: &mut Strut) {
        let mut stack = vec![b];
        while let Some(b) = stack.pop() {
            let x = self.t.b(b);
            if x.is(OOF | FLOAT) {
                continue;
            }
            let m = margins(x.style(), cb_w).used();
            s.add(m.t);
            s.add(m.b);
            stack.extend(x.flow.iter());
        }
    }

    /// Desplazamiento `relative` de una caja, con el de las cajas en linea que la contienen.
    fn relative_shift(&self, c: u32, cs: (f32, Option<f32>)) -> (f32, f32) {
        let mut rel = relative_offset(self.t.b(c).style(), cs.0, cs.1);
        let mut p = self.t.b(c).parent;
        while p != NONE && self.t.b(p).kind == Kind::Inline {
            let r = relative_offset(self.t.b(p).style(), cs.0, cs.1);
            rel = (rel.0 + r.0, rel.1 + r.1);
            p = self.t.b(p).parent;
        }
        rel
    }

    // --- Flotados ---

    fn float_size(&mut self, c: u32, cs: (f32, Option<f32>)) -> (f32, Option<f32>, Sides) {
        let st = self.st(c);
        let m = margins(&st, cs.0).used();
        let avail = (cs.0 - m.hor()).max(0.0);
        if self.t.b(c).kind == Kind::Replaced {
            return (self.replaced_size(c, cs.0, cs.1, avail).0, None, m);
        }
        (self.used_width(c, avail, true, cs), None, m)
    }

    /// Ancho de la caja de margen de un flotado.
    pub fn float_width(&mut self, c: u32, cs: (f32, Option<f32>)) -> f32 {
        let (w, _, m) = self.float_size(c, cs);
        if self.t.b(c).kind == Kind::Table {
            let f = self.layout(c, &Constraint::new(w, cs.0, cs.1));
            return self.f.get(f).w + m.hor();
        }
        w + m.hor()
    }

    /// La forma de `shape-outside` del flotado `c`, con caja de borde de `border_box` y margenes
    /// `margin` (los del eje en que se coloca).
    fn float_shape(&mut self, c: u32, border_box: (f32, f32), margin: Sides, cb_w: f32) -> Option<Rc<FloatShape>> {
        if self.st(c).rare_box.shape_outside == ShapeOutside::None {
            return None;
        }
        let st = self.t.paint_style(c).clone();
        let turned = self.t.b(c).is(TURNED);
        let boxes = FloatBoxes {
            border_box: if turned { (border_box.1, border_box.0) } else { border_box },
            margin: if turned { margins(&st, cb_w).used() } else { margin },
            border: style_border(&st),
            padding: padding(&st, cb_w),
            shape_margin: shape_margin(&st, cb_w),
            turned,
        };
        // La de la pasada anterior vale mientras no cambie lo que la decide.
        if let Some((old, at, shape)) = self.t.shapes.get(&c)
            && Rc::ptr_eq(old, &st)
            && *at == boxes
        {
            return Some(shape.clone());
        }
        // Antes de hacer otra se suelta la que hubiera, con sus tramos.
        self.t.shapes.remove(&c);
        self.t.image_shapes |= st.rare_box.shape_outside.image().is_some();
        let (repl, spent) = (self.repl, &mut self.mask_pixels);
        let mask = |w: u32, h: u32| {
            *spent = spent.saturating_add(w as usize * h as usize);
            (*spent <= MAX_SHAPE_MASK_PIXELS).then(|| repl.shape_mask(&st, w, h)).flatten()
        };
        let shape = Rc::new(FloatShape::new(&st, &boxes, &self.t.shape_edges, mask)?);
        self.t.shapes.insert(c, (st, boxes, shape.clone()));
        Some(shape)
    }

    /// Coloca un flotado en `span` (izquierda, derecha, altura minima del contexto).
    pub fn place_float(&mut self, c: u32, bfc: &mut Bfc, span: (f32, f32, f32), cs: (f32, Option<f32>)) -> Link {
        let st = self.st(c);
        let host = self.t.b(c).host;
        let host_rtl = host != NONE && rtl(self.t.b(host).style());
        let (w, h, m) = self.float_size(c, cs);
        let frag = self.layout(c, &Constraint::new(w, cs.0, cs.1).height(h));
        let (fw, fh) = (self.f.get(frag).w, self.f.get(frag).h);
        let mut y = span.2;
        if let Some(d) = bfc.clearance(st.layout.clear, host_rtl) {
            y = y.max(d);
        }
        let size = ((fw + m.hor()).max(0.0), fh + m.ver());
        let shape = self.float_shape(c, (fw, fh), m, cs.0);
        let (x, y) = bfc.place(size, is_left(&st, host_rtl), shape, (y, span.0, span.1));
        let rel = self.relative_shift(c, cs);
        Link { frag, x: x + m.l + rel.0, y: y + m.t + rel.1 }
    }

    // --- Anchos intrinsecos ---

    pub fn block_min_max(&mut self, b: u32) -> (f32, f32) {
        let (mut min, mut max) = if self.t.b(b).is(IFC) { self.inline_min_max(b) } else { (0.0, 0.0) };
        let st = self.st(b);
        if st.layout.content_visibility == ContentVisibility::Hidden {
            return (0.0, 0.0);
        }
        // Anchos de los flotados seguidos por cada lado.
        let mut floats = (0.0f32, 0.0f32);
        for i in 0..self.t.b(b).flow.len() {
            let c = self.t.b(b).flow[i];
            let x = self.t.b(c);
            if x.is(OOF | MARKER_OUT) {
                continue;
            }
            let cst = x.style().clone();
            let (is_float, is_bfc) = (x.is(FLOAT), x.is(BFC));
            let (mn, mx) = self.outer_contribution(c);
            min = min.max(mn);
            let clear = cst.layout.clear;
            if clear != Clear::None {
                max = max.max(floats.0 + floats.1);
                if matches!(clear, Clear::Left | Clear::Both | Clear::InlineStart) {
                    floats.0 = 0.0;
                }
                if matches!(clear, Clear::Right | Clear::Both | Clear::InlineEnd) {
                    floats.1 = 0.0;
                }
            }
            if is_float {
                if is_left(&cst, rtl(&st)) {
                    floats.0 += mx
                } else {
                    floats.1 += mx
                }
                continue;
            }
            let side = floats.0 + floats.1;
            max = max.max(if is_bfc { side + mx } else { side.max(mx) });
            floats = (0.0, 0.0);
        }
        max = max.max(floats.0 + floats.1);
        if self.t.b(b).is(MULTICOL) {
            return self.multicol_min_max(&st, (min, max));
        }
        (min, max.max(min))
    }

    /// Donde empieza una linea vacia del bloque `b` de ancho `w` desde `x`: la unica linea es la
    /// ultima, asi que manda `text-align-last` si lo hay.
    fn empty_line_start(&self, b: u32, x: f32, w: f32, rtl: bool) -> f32 {
        let st = &self.t.b(b).style();
        let align = match st.text.text_align_last {
            TextAlignLast::Auto => self.text_align(b),
            TextAlignLast::Start => TextAlign::Start,
            TextAlignLast::End => TextAlign::End,
            TextAlignLast::Left => TextAlign::Left,
            TextAlignLast::Right => TextAlign::Right,
            TextAlignLast::Center => TextAlign::Center,
            TextAlignLast::Justify => TextAlign::Justify,
        };
        match align {
            TextAlign::Center | TextAlign::WebkitCenter => x + w / 2.0,
            TextAlign::Right | TextAlign::WebkitRight => x + w,
            TextAlign::Left | TextAlign::WebkitLeft => x,
            TextAlign::End if !rtl => x + w,
            TextAlign::End => x,
            _ if rtl => x + w,
            _ => x,
        }
    }
}

/// Baja el contenido de un fragmento sin mover su caja.
pub(crate) fn shift_content(f: &mut Frag, oofs: &mut [Oof], dy: f32) {
    if dy == 0.0 {
        return;
    }
    f.kids.iter_mut().for_each(|k| k.y += dy);
    if let Some(l) = &mut f.lines {
        l.lines.iter_mut().for_each(|l| l.rect.y += dy);
        l.items.iter_mut().for_each(|i| i.rect.y += dy);
    }
    oofs.iter_mut().for_each(|o| o.y += dy);
    f.first += dy;
    f.last += dy;
}
