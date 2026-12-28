//! La forma de un flotado (`shape-outside`, CSS Shapes 1): hasta donde llega en cada franja
//! horizontal, para acortar las lineas que la rodean.
//!
//! La forma es su contorno en tramos rectos, en coordenadas de la caja de margen. En una franja,
//! sus extremos estan en el contorno: basta recortar cada tramo, y con `shape-margin` anadir un
//! disco en sus puntas y correrlo a sus lados.

use crate::geom::{Rect, Sides};
use crate::limits::{MAX_SHAPE_EDGES, MAX_SHAPE_IMAGE_SIDE, MAX_SHAPE_LIVE_EDGES, MAX_SHAPE_VISITS};
use sillar_css::motion::Track;
use sillar_css::values::{BasicShape, PathData, ShapeBox, ShapeOutside};
use sillar_css::{ComputedStyle, LengthPercentage};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// El alfa de una imagen o de un degradado, por filas.
#[derive(Debug)]
pub struct AlphaMask {
    pub width: u32,
    pub height: u32,
    pub alpha: Arc<[u8]>,
}

/// Holgura para que lo que solo toca una franja no cuente.
const TOUCH: f32 = 1.0 / 128.0;

type P = (f32, f32);

/// Lo que gastan las formas de la pagina: es dato suyo y lleva tope.
#[derive(Default, Debug)]
pub(crate) struct ShapeUse {
    /// Los tramos que tienen vivos todas.
    pub live: Cell<usize>,
    /// Los tramos mirados por las lineas en esta pasada de layout.
    pub visited: Cell<usize>,
}

pub(crate) type LiveEdges = Rc<ShapeUse>;

/// La parte de [`ShapeUse::live`] de una forma, que se devuelve al soltarla.
#[derive(Debug)]
struct Held(LiveEdges, usize);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.live.set(self.0.live.get().saturating_sub(self.1));
    }
}

impl PartialEq for Held {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct FloatShape {
    /// Tramos, cada uno con su punta de arriba primero, ordenados por ella.
    edges: Vec<(P, P)>,
    /// El punto mas bajo de los tramos hasta cada uno.
    reach: Vec<f32>,
    margin: f32,
    /// La caja de margen, que recorta la forma.
    size: P,
    held: Option<Held>,
}

/// Una forma ya hecha, con el estilo y las cajas de las que salio.
pub(crate) type Cached = (Rc<ComputedStyle>, FloatBoxes, Rc<FloatShape>);

/// Las cajas de un flotado, en coordenadas fisicas: con su estilo, todo lo que decide la forma.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct FloatBoxes {
    /// Ancho y alto de la caja de borde.
    pub border_box: P,
    pub margin: Sides,
    pub border: Sides,
    pub padding: Sides,
    /// `shape-margin` en pixeles.
    pub shape_margin: f32,
    /// Girado un cuarto de vuelta: el flotado se coloca en un contenedor vertical.
    pub turned: bool,
}

/// `shape-margin` en pixeles; sus porcentajes son del ancho del bloque contenedor.
pub(crate) fn shape_margin(st: &ComputedStyle, cb_w: f32) -> f32 {
    let margin = match &st.rare_box.shape_margin.0 {
        LengthPercentage::Px(v) => *v,
        l => l.resolve(cb_w),
    };
    if margin.is_finite() { margin.clamp(0.0, crate::geom::MAX_LEN) } else { 0.0 }
}

impl FloatBoxes {
    fn size(&self) -> P {
        (self.border_box.0 + self.margin.hor(), self.border_box.1 + self.margin.ver())
    }

    fn content(&self) -> Rect {
        let (m, b, p) = (self.margin, self.border, self.padding);
        let (w, h) = self.border_box;
        Rect::new(m.l + b.l + p.l, m.t + b.t + p.t, (w - b.hor() - p.hor()).max(0.0), (h - b.ver() - p.ver()).max(0.0))
    }

    /// El rectangulo de una caja, respecto a la de margen, y los radios de sus esquinas.
    fn reference(&self, st: &ComputedStyle, which: ShapeBox) -> (Rect, [P; 4]) {
        let (m, b, p) = (self.margin, self.border, self.padding);
        let (w, h) = self.border_box;
        let s = &st.surround;
        let mut radii = [&s.border_top_left_radius, &s.border_top_right_radius, &s.border_bottom_right_radius, &s.border_bottom_left_radius]
            .map(|c| (c.x.resolve_non_negative(w), c.y.resolve_non_negative(h)));
        // Las esquinas que no caben se reducen todas a la vez.
        let fit = |a: f32, b: f32, side: f32| if a + b > side && a + b > 0.0 { side / (a + b) } else { 1.0 };
        let f = fit(radii[0].0, radii[1].0, w).min(fit(radii[3].0, radii[2].0, w)).min(fit(radii[0].1, radii[3].1, h)).min(fit(radii[1].1, radii[2].1, h));
        radii = radii.map(|r| (r.0 * f, r.1 * f));
        // Lo que separa cada caja de la de borde, hacia dentro.
        let inset = match which {
            ShapeBox::Margin => Sides { t: -m.t, r: -m.r, b: -m.b, l: -m.l },
            ShapeBox::Border => Sides::default(),
            ShapeBox::Padding => b,
            ShapeBox::Content => b + p,
        };
        let sides = [(inset.l, inset.t), (inset.r, inset.t), (inset.r, inset.b), (inset.l, inset.b)];
        for (r, (dx, dy)) in radii.iter_mut().zip(sides) {
            let one = |radius: f32, by: f32| {
                if which != ShapeBox::Margin {
                    return (radius - by).max(0.0);
                }
                // La caja de margen redondea como la sombra: un radio pequeno crece menos.
                let margin = -by;
                let ratio = if margin > 0.0 { radius / margin } else { 1.0 };
                let grow = if ratio < 1.0 { margin * (1.0 + (ratio - 1.0).powi(3)) } else { margin };
                (radius + grow).max(0.0)
            };
            *r = (one(r.0, dx), one(r.1, dy));
        }
        let rect = Rect::new(m.l + inset.l, m.t + inset.t, (w - inset.hor()).max(0.0), (h - inset.ver()).max(0.0));
        (rect, radii)
    }
}

/// Los tramos que se van juntando, ya en la caja de margen.
#[derive(Default)]
struct Edges {
    list: Vec<(P, P)>,
    over: bool,
}

impl Edges {
    fn push(&mut self, a: P, b: P) {
        if self.list.len() >= MAX_SHAPE_EDGES {
            self.over = true;
        } else if [a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite()) {
            self.list.push((a, b));
        }
    }

    /// El contorno de `track` desplazado a `at`. Sin margen, lo que no encierra nada no cuenta.
    fn track(&mut self, track: &Track, at: P, margin: f32) {
        let mut own = Vec::new();
        let mut area = false;
        let mut line: Option<(P, P)> = None;
        track.outline(|a, b| {
            if own.len() > MAX_SHAPE_EDGES {
                return;
            }
            let (a, b) = ((a.0 + at.0, a.1 + at.1), (b.0 + at.0, b.1 + at.1));
            // Encierra algo si no todos sus puntos estan en la misma recta.
            for p in [a, b] {
                match line {
                    None => line = Some((p, p)),
                    Some((from, to)) if from == to => line = Some((from, p)),
                    Some((from, to)) => {
                        let (u, v) = ((to.0 - from.0, to.1 - from.1), (p.0 - from.0, p.1 - from.1));
                        area |= (u.0 * v.1 - u.1 * v.0).abs() > 1e-3 * u.0.hypot(u.1);
                    }
                }
            }
            own.push((a, b));
        });
        if area || margin > 0.0 {
            own.into_iter().for_each(|(a, b)| self.push(a, b));
        }
    }

    /// Los pixeles de `mask`, estirada a `at`, cuyo alfa pasa de `threshold`: de cada tira de filas
    /// iguales, su primer y su ultimo borde. Con `turned` se mira por columnas: en vertical las
    /// lineas preguntan hasta donde llega la forma de arriba abajo.
    fn mask(&mut self, mask: &AlphaMask, at: Rect, threshold: f32, turned: bool) {
        let (w, h) = (mask.width as usize, mask.height as usize);
        if w == 0 || h == 0 || at.w <= 0.0 || at.h <= 0.0 || mask.alpha.len() < w.saturating_mul(h) {
            return;
        }
        let limit = threshold * 255.0;
        let (sx, sy) = (at.w / w as f32, at.h / h as f32);
        // `u` va a lo largo de la tira y `v` cruza de una tira a otra.
        let (length, strips) = if turned { (h, w) } else { (w, h) };
        let strip = |v: usize| {
            let lit = |u: &usize| f32::from(mask.alpha[if turned { u * w + v } else { v * w + u }]) > limit;
            Some(((0..length).find(lit)?, (0..length).rfind(lit)? + 1))
        };
        let point = |u: usize, v: usize| {
            let (x, y) = if turned { (v, u) } else { (u, v) };
            (at.x + x as f32 * sx, at.y + y as f32 * sy)
        };
        let mut run = (0, strip(0));
        for v in 1..=strips {
            let next = (v < strips).then(|| strip(v)).flatten();
            if v < strips && next == run.1 {
                continue;
            }
            if let Some((from, to)) = run.1 {
                for u in [from, to] {
                    self.push(point(u, run.0), point(u, v));
                }
            }
            run = (v, next);
        }
    }
}

impl FloatShape {
    /// La forma que pide `st` (el estilo fisico) para un flotado; `None` si es su caja de margen.
    /// `image` da el alfa de la imagen para un ancho y un alto de contenido.
    pub fn new(st: &ComputedStyle, boxes: &FloatBoxes, live: &LiveEdges, image: impl FnOnce(u32, u32) -> Option<Rc<AlphaMask>>) -> Option<Self> {
        let rare = &st.rare_box;
        if rare.shape_outside == ShapeOutside::None || live.live.get() >= MAX_SHAPE_LIVE_EDGES {
            return None;
        }
        let margin = boxes.shape_margin;
        let mut edges = Edges::default();
        match &rare.shape_outside {
            ShapeOutside::None => return None,
            ShapeOutside::Box(which) => {
                let (r, radii) = boxes.reference(st, *which);
                edges.track(&Track::rounded_rect((r.x, r.y, r.w, r.h), radii), (0.0, 0.0), margin);
            }
            ShapeOutside::Shape { shape, reference, .. } => {
                let (r, _) = boxes.reference(st, *reference);
                // Demasiados puntos u ordenes ni se aplanan.
                let long = match &**shape {
                    BasicShape::Polygon { points, .. } => points.len(),
                    BasicShape::Path { data: PathData::Path(list), .. } => list.len(),
                    BasicShape::Shape(s) => s.commands.len(),
                    _ => 0,
                };
                if long > MAX_SHAPE_EDGES {
                    return None;
                }
                edges.track(&Track::basic_shape(shape, (r.w, r.h)), (r.x, r.y), margin);
            }
            ShapeOutside::Image(_) => {
                let at = boxes.content();
                let side = |v: f32| (v.round().max(0.0) as u32).min(MAX_SHAPE_IMAGE_SIDE);
                // Sin imagen que leer (aun no esta, fallo o su origen no lo permite) es como `none`.
                let mask = image(side(at.w), side(at.h))?;
                edges.mask(&mask, at, rare.shape_image_threshold.0, boxes.turned);
            }
        }
        // Una forma que pasa del tope se trata como si no estuviera: recortarla daria otra.
        if edges.over {
            return None;
        }
        let mut size = boxes.size();
        let mut list = edges.list;
        if boxes.turned {
            // La izquierda del girado es lo de arriba y su parte de arriba, la derecha.
            let turn = |p: P| (p.1, size.0 - p.0);
            list.iter_mut().for_each(|e| *e = (turn(e.0), turn(e.1)));
            size = (size.1, size.0);
        }
        let total = live.live.get().saturating_add(list.len());
        if total > MAX_SHAPE_LIVE_EDGES {
            return None;
        }
        live.live.set(total);
        let held = Some(Held(live.clone(), list.len()));
        Some(Self { held, ..Self::sorted(list, margin, size) })
    }

    fn sorted(mut edges: Vec<(P, P)>, margin: f32, size: P) -> Self {
        for e in &mut edges {
            if e.1.1 < e.0.1 {
                *e = (e.1, e.0);
            }
        }
        edges.sort_by(|a, b| a.0.1.total_cmp(&b.0.1));
        let mut low = f32::MIN;
        let reach = edges.iter().map(|e| (low = low.max(e.1.1), low).1).collect();
        Self { edges, reach, margin, size, held: None }
    }

    /// De donde a donde llega la forma en la franja `[y0, y1)`; `None` si no pasa por ella.
    pub fn extent(&self, y0: f32, y1: f32) -> Option<(f32, f32)> {
        let (top, bottom) = (y0.max(0.0), y1.min(self.size.1));
        if bottom - top <= 0.0 {
            return None;
        }
        let touch = TOUCH.min((bottom - top) / 2.0);
        let (a, b) = (top + touch, bottom - touch);
        let m = self.margin;
        let end = self.edges.partition_point(|e| e.0.1 <= b + m);
        let start = self.reach[..end].partition_point(|&low| low < a - m);
        // Pasado el tope de la pasada, la caja de margen.
        if let Some(Held(used, _)) = &self.held {
            used.visited.set(used.visited.get().saturating_add(end.saturating_sub(start)));
            if used.visited.get() > MAX_SHAPE_VISITS {
                return Some((0.0, self.size.0));
            }
        }
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        let mut add = |x: f32| (lo, hi) = (lo.min(x), hi.max(x));
        // El trozo del tramo que cae dentro de la franja.
        let clip = |p: P, q: P, add: &mut dyn FnMut(f32)| {
            let (p, q) = if p.1 <= q.1 { (p, q) } else { (q, p) };
            if q.1 < a || p.1 > b {
                return;
            }
            if q.1 - p.1 <= f32::EPSILON {
                add(p.0);
                add(q.0);
                return;
            }
            for y in [a.max(p.1), b.min(q.1)] {
                add(p.0 + (q.0 - p.0) * (y - p.1) / (q.1 - p.1));
            }
        };
        for &(p, q) in &self.edges[start..end] {
            if q.1 < a - m {
                continue;
            }
            if m <= 0.0 {
                clip(p, q, &mut add);
                continue;
            }
            for c in [p, q] {
                let d = (a - c.1).max(c.1 - b).max(0.0);
                if d < m {
                    let reach = (m * m - d * d).sqrt();
                    add(c.0 - reach);
                    add(c.0 + reach);
                }
            }
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let len = dx.hypot(dy);
            if len > 0.0 {
                let (nx, ny) = (-dy / len * m, dx / len * m);
                for k in [1.0, -1.0] {
                    clip((p.0 + k * nx, p.1 + k * ny), (q.0 + k * nx, q.1 + k * ny), &mut add);
                }
            }
        }
        // Recortada por la caja de margen.
        (lo <= hi && hi >= 0.0 && lo <= self.size.0).then(|| (lo.max(0.0), hi.min(self.size.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn triangle(margin: f32) -> FloatShape {
        FloatShape::sorted(vec![((0.0, 0.0), (0.0, 100.0)), ((0.0, 100.0), (100.0, 100.0)), ((100.0, 100.0), (0.0, 0.0))], margin, (100.0, 100.0))
    }

    #[test]
    fn a_strip_reaches_as_far_as_the_shape_does_inside_it() {
        let t = triangle(0.0);
        let right = |y0, y1| t.extent(y0, y1).map(|e| e.1.round());
        assert_eq!(right(0.0, 25.0), Some(25.0));
        assert_eq!(right(50.0, 75.0), Some(75.0));
        assert_eq!(right(75.0, 400.0), Some(100.0));
        assert_eq!(right(100.0, 120.0), None);
        assert_eq!(right(-20.0, 0.0), None);
    }

    #[test]
    fn past_the_budget_of_a_pass_a_shape_is_its_margin_box() {
        let used = LiveEdges::default();
        let mut t = triangle(0.0);
        t.held = Some(Held(used.clone(), 3));
        assert_eq!(t.extent(0.0, 25.0).map(|e| e.1.round()), Some(25.0));
        used.visited.set(MAX_SHAPE_VISITS);
        assert_eq!(t.extent(0.0, 25.0), Some((0.0, 100.0)));
    }

    #[test]
    fn the_shape_margin_is_round_and_clipped_to_the_margin_box() {
        let t = triangle(10.0);
        // La distancia se mide en perpendicular a la diagonal: 10 * raiz de 2 en horizontal.
        let at = t.extent(20.0, 40.0).unwrap();
        assert!((at.1 - (40.0 + 10.0 * 2f32.sqrt())).abs() < 0.05, "{at:?}");
        assert_eq!(at.0, 0.0);
        assert_eq!(t.extent(80.0, 100.0).unwrap().1, 100.0);
    }

    /// Con muchos flotados las cajas van por el indice de franjas, pero las lineas siguen la forma.
    #[test]
    fn lines_follow_the_shape_also_among_many_floats() {
        use crate::block::Bfc;
        use crate::fragment::FloatBox;
        let mut bfc = Bfc::default();
        for i in 0..200 {
            let right = Rect::new(900.0 - i as f32, 0.0, 1.0, 300.0);
            bfc.add(FloatBox { rect: right, left: false, shape: None });
        }
        bfc.band(0.0, 25.0, 0.0, 1000.0);
        assert!(bfc.indexed());
        bfc.add(FloatBox { rect: Rect::new(0.0, 0.0, 100.0, 100.0), left: true, shape: Some(Rc::new(triangle(0.0))) });
        assert_eq!(bfc.band(0.0, 25.0, 0.0, 1000.0), (100.0, 701.0));
        let line = bfc.line_band(0.0, 25.0, 0.0, 1000.0);
        assert!((line.0 - 25.0).abs() < 0.1 && line.1 == 701.0, "{line:?}");
    }
}
