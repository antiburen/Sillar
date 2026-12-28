//! Esquinas con forma (`corner-shape`) en la lista de pintado. Las de siempre van como radios; las
//! demas se dibujan con los trazados que la lista ya tiene: su formato no cambia.

use crate::display::Recorder;
use sillar_corners::{Contour, is_round};
use sillar_gfx::border::{curved_regions, shade, side_groups, used_widths};
use sillar_gfx::{BlendMode, BorderSide, BorderStyle, Color, FillRule, Filter, LineCap, Path, Point, Radii, Rect, Stroke};

/// Mayor desenfoque de una sombra con forma, en pixeles.
const MAX_BLUR: f32 = 500.0;

/// Las esquinas con las que se pinta o recorta un rectangulo.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Corners {
    /// Elipses, o rectas.
    Round(Radii),
    Shaped(Shape),
}

/// Esquinas con forma, respecto al rectangulo que se da junto a ellas: la caja de borde es ese
/// rectangulo crecido `insets` (arriba, derecha, abajo, izquierda).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shape {
    pub corners: sillar_corners::Corners,
    pub insets: [f32; 4],
}

impl Default for Corners {
    fn default() -> Self {
        Corners::Round(Radii::default())
    }
}

impl From<Radii> for Corners {
    fn from(r: Radii) -> Self {
        Corners::Round(r)
    }
}

/// `r` metido `d` (arriba, derecha, abajo, izquierda) por cada lado.
fn inset(r: Rect, d: [f32; 4]) -> Rect {
    Rect::new(r.x + d[3], r.y + d[0], (r.w - d[1] - d[3]).max(0.0), (r.h - d[0] - d[2]).max(0.0))
}

impl Corners {
    /// Las de una caja de borde de `w` por `h` con los radios ya ajustados a sus lados y el
    /// parametro de cada esquina.
    pub fn new(radii: Radii, k: [f32; 4], w: f32, h: f32) -> Corners {
        if is_round(k) || radii.is_zero() {
            return Corners::Round(radii);
        }
        // Dos esquinas concavas opuestas tampoco pueden solaparse.
        let f = sillar_corners::scale_factor(w, h, radii.0, k);
        let radii = radii.0.map(|(x, y)| (x * f, y * f));
        Corners::Shaped(Shape { corners: sillar_corners::Corners { radii, k }, insets: [0.0; 4] })
    }

    pub fn is_zero(&self) -> bool {
        match self {
            Corners::Round(r) => r.is_zero(),
            Corners::Shaped(_) => false,
        }
    }

    /// Las del rectangulo que queda al meter el suyo `d` (arriba, derecha, abajo, izquierda).
    pub fn adjusted(&self, d: [f32; 4]) -> Corners {
        match self {
            Corners::Round(r) => Corners::Round(r.adjusted(d)),
            Corners::Shaped(s) => Corners::Shaped(s.adjusted(d)),
        }
    }

    /// Deja recta la esquina `c` (la superior izquierda es la 0, en el sentido del reloj).
    pub fn square(&mut self, c: usize) {
        match self {
            Corners::Round(r) => r.0[c % 4] = (0.0, 0.0),
            Corners::Shaped(s) => s.corners.radii[c % 4] = (0.0, 0.0),
        }
    }
}

impl Shape {
    fn adjusted(&self, d: [f32; 4]) -> Shape {
        Shape { corners: self.corners, insets: std::array::from_fn(|i| self.insets[i] + d[i]) }
    }

    /// Las mismas en otra escala.
    pub(crate) fn scaled(&self, x: f32, y: f32) -> Shape {
        let [t, r, b, l] = self.insets;
        let radii = self.corners.radii.map(|(a, b)| (a * x, b * y));
        Shape { corners: sillar_corners::Corners { radii, k: self.corners.k }, insets: [t * y, r * x, b * y, l * x] }
    }

    /// El contorno de `r` como trazado cerrado.
    fn path(&self, r: Rect) -> Path {
        let [t, right, b, l] = self.insets;
        let outline = Contour::new(r.w + l + right, r.h + t + b, &self.corners, self.insets).polygon();
        polygon(outline.iter().map(|&(x, y)| (x + r.x - l, y + r.y - t)))
    }

    /// El contorno de `r` metido `d` por cada lado.
    fn path_inside(&self, r: Rect, d: [f32; 4]) -> Path {
        self.adjusted(d).path(inset(r, d))
    }
}

fn polygon(points: impl Iterator<Item = (f32, f32)>) -> Path {
    let mut p = Path::new();
    for (x, y) in points {
        if p.is_empty() {
            p.move_to(x, y);
        } else {
            p.line_to(x, y);
        }
    }
    p.close();
    p
}

/// Lo de `outside` que no cubre `hole` (con `EvenOdd`), si `hole` queda dentro.
fn around(outside: Rect, hole: Path) -> Path {
    let mut p = Path::rect(outside);
    p.verbs.extend(hole.verbs);
    p.points.extend(hole.points);
    p
}

fn moved(mut p: Path, by: Point) -> Path {
    for q in &mut p.points {
        *q = Point::new(q.x + by.x, q.y + by.y);
    }
    p
}

impl Recorder {
    pub(crate) fn shaped_clip(&mut self, r: Rect, shape: &Shape) {
        self.push_clip_path(shape.path(r), FillRule::NonZero);
    }

    pub(crate) fn shaped_fill(&mut self, r: Rect, shape: &Shape, paint: sillar_gfx::Paint) {
        self.fill_path(shape.path(r), FillRule::NonZero, paint);
    }

    /// El borde va entre el contorno exterior y el interior (3.9.4).
    pub(crate) fn shaped_border(&mut self, r: Rect, shape: &Shape, sides: &[BorderSide; 4]) {
        let w = used_widths(sides);
        if w.iter().all(|&v| v <= 0.0) {
            return;
        }
        let (uniform, groups) = side_groups(sides, w);
        let regions = curved_regions(r, w);
        self.shaped_clip(r, shape);
        for (side, &group) in groups.iter().enumerate().filter(|g| *g.1 != 0) {
            let s = sides[side];
            if !uniform {
                let mut p = Path::new();
                for k in (0..4).filter(|k| group >> k & 1 != 0) {
                    let region = polygon(regions[k].iter().copied());
                    p.verbs.extend(region.verbs);
                    p.points.extend(region.points);
                }
                self.push_clip_path(p, FillRule::NonZero);
            }
            // La franja entre las fracciones `a` y `b` del grosor (0 = exterior, 1 = interior).
            let mut ring = |a: f32, b: f32, color: Color| {
                if color.a == 0 {
                    return;
                }
                if a > 0.0 {
                    self.push_clip_path(shape.path_inside(r, w.map(|x| x * a)), FillRule::NonZero);
                }
                self.fill_path(around(r.inflate(1.0, 1.0), shape.path_inside(r, w.map(|x| x * b))), FillRule::EvenOdd, color);
                if a > 0.0 {
                    self.pop();
                }
            };
            let top_left = side == 0 || side == 3;
            let dark = shade(s.color, 0.5);
            match s.style {
                BorderStyle::Solid | BorderStyle::None | BorderStyle::Hidden => ring(0.0, 1.0, s.color),
                BorderStyle::Double if w[side] < 3.0 => ring(0.0, 1.0, s.color),
                BorderStyle::Double => {
                    ring(0.0, 1.0 / 3.0, s.color);
                    ring(2.0 / 3.0, 1.0, s.color);
                }
                BorderStyle::Groove | BorderStyle::Ridge => {
                    let (a, b) = if (s.style == BorderStyle::Groove) == top_left { (dark, s.color) } else { (s.color, dark) };
                    ring(0.0, 0.5, a);
                    ring(0.5, 1.0, b);
                }
                BorderStyle::Inset | BorderStyle::Outset => ring(0.0, 1.0, if (s.style == BorderStyle::Inset) == top_left { dark } else { s.color }),
                BorderStyle::Dashed | BorderStyle::Dotted => {
                    let width = w[side];
                    let stroke = if s.style == BorderStyle::Dashed {
                        Stroke { width, dashes: vec![width * 3.0, width * 3.0], ..Default::default() }
                    } else {
                        Stroke { width, cap: LineCap::Round, dashes: vec![0.0, width * 2.0], ..Default::default() }
                    };
                    self.stroke_path(shape.path_inside(r, w.map(|x| x / 2.0)), stroke, s.color);
                }
            }
            if !uniform {
                self.pop();
            }
        }
        self.pop();
    }

    /// La sombra tiene la forma del contorno de su borde: el de la caja separado de ella lo que
    /// dice `spread`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn shaped_shadow(&mut self, r: Rect, shape: &Shape, offset: Point, blur: f32, spread: f32, color: Color, inset: bool) {
        if !(r.is_finite() && offset.x.is_finite() && offset.y.is_finite() && blur.is_finite() && spread.is_finite()) {
            return;
        }
        let sigma = (blur.max(0.0) / 2.0).min(MAX_BLUR / 2.0);
        let reach = 3.0 * sigma + offset.x.abs() + offset.y.abs() + spread.abs() + 4.0;
        let fill = if inset {
            self.shaped_clip(r, shape);
            let edge = moved(shape.path_inside(r, [spread; 4]), offset);
            (around(r.inflate(reach, reach), edge), FillRule::EvenOdd)
        } else {
            let edge = moved(shape.path_inside(r, [-spread; 4]), offset);
            // Por fuera de la caja: nunca por debajo de ella.
            let all = r.inflate(2.0 * reach, 2.0 * reach);
            self.push_clip_path(around(all, shape.path(r)), FillRule::EvenOdd);
            (edge, FillRule::NonZero)
        };
        if sigma > 0.0 {
            self.push_layer(1.0, BlendMode::Normal, vec![Filter::Blur(sigma)]);
        }
        self.fill_path(fill.0, fill.1, color);
        if sigma > 0.0 {
            self.pop();
        }
        self.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_gfx::{RenderOptions, Renderer, Transform};

    const VIEW: Rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    const BOX: Rect = Rect::new(10.0, 10.0, 80.0, 80.0);
    const RED: Color = Color::rgb(255, 0, 0);

    /// Muescas de 30 en las cuatro esquinas.
    fn notched() -> Corners {
        Corners::new(Radii::uniform(30.0), [f32::NEG_INFINITY; 4], BOX.w, BOX.h)
    }

    /// El pixel `(x, y)` de la lista, en BGRA.
    fn pixels(r: Recorder) -> impl Fn(usize, usize) -> [u8; 4] {
        let list = r.finish().list;
        let mut out = vec![0; 100 * 100 * 4];
        Renderer::new(RenderOptions::default(), 1 << 20, 1 << 20).render(&list, &mut out, 100, 100, 400, &[]);
        move |x, y| std::array::from_fn(|i| out[(y * 100 + x) * 4 + i])
    }

    #[test]
    fn round_corners_keep_their_radii() {
        let radii = Radii::uniform(8.0);
        assert_eq!(Corners::new(radii, [1.0; 4], 80.0, 80.0), Corners::Round(radii));
        assert_eq!(Corners::new(Radii::default(), [0.0; 4], 80.0, 80.0), Corners::default());
        assert!(!notched().is_zero());
    }

    #[test]
    fn a_video_hole_takes_the_shape() {
        let mut r = Recorder::new(VIEW, VIEW, Color::WHITE);
        r.rect(VIEW, RED);
        assert!(r.hole(1, BOX, BOX, notched()));
        let at = pixels(r);
        assert_eq!(at(50, 50)[3], 0, "hueco");
        assert_eq!(at(50, 12)[3], 0);
        assert_eq!(at(20, 20), [0, 0, 255, 255], "lo recortado de la esquina sigue pintado");
        assert_eq!(at(80, 80), [0, 0, 255, 255]);
    }

    #[test]
    fn backdrop_filters_stay_inside_the_shape() {
        let mut r = Recorder::new(VIEW, VIEW, Color::WHITE);
        r.rect(VIEW, RED);
        r.backdrop(BOX, notched(), vec![Filter::Invert(1.0)]);
        let at = pixels(r);
        assert_eq!(at(50, 50), [255, 255, 0, 255]);
        assert_eq!(at(20, 20), [0, 0, 255, 255]);
    }

    #[test]
    fn a_frame_slot_keeps_the_shape_in_device_pixels() {
        let mut r = Recorder::new(VIEW, VIEW, Color::WHITE);
        r.frame_slot(1, &BOX, true, notched().adjusted([4.0; 4]), 1000);
        r.push_transform(Transform::scale(2.0, 0.5));
        r.frame_slot(2, &BOX, true, notched(), 1000);
        r.pop();
        r.push_transform(Transform::rotate(0.3));
        r.frame_slot(3, &BOX, true, notched(), 1000);
        r.pop();
        r.frame_slot(4, &BOX, true, Radii::uniform(5.0), 1000);
        let slots = r.finish().slots;
        let shapes: Vec<Option<Shape>> = slots.iter().map(|s| s.shape).collect();
        assert_eq!(shapes[0].map(|s| s.insets), Some([4.0; 4]));
        assert_eq!(shapes[1].map(|s| s.corners.radii[0]), Some((60.0, 15.0)));
        assert_eq!((shapes[2], shapes[3]), (None, None));
    }
}
