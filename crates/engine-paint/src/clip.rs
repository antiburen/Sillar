//! `clip-path` de las cajas HTML: su trazado, el `<clipPath>` que cite y si un punto queda a la
//! vista.

use crate::boxes::reference_box;
use crate::{Boxes, FAR, Host, Scene, svg};
use sillar_css::ComputedStyle;
use sillar_css::values::*;
use sillar_dom::{Document, NodeId};
use sillar_gfx::{Builder, DisplayList, FillRule, Path, Point, Radii, Rect};
use sillar_layout::PaintItem;
use sillar_text::TextShaper;
use std::hash::{Hash, Hasher};

/// Con que se recorta una caja: trazados que cortan uno tras otro y, si no bastan, un alfa.
#[derive(Default)]
pub struct Cut {
    pub paths: Vec<(Path, FillRule)>,
    pub cover: Option<Cover>,
}

/// El alfa de un recorte que no se puede hacer con trazados: sus ordenes, en px de CSS desde la
/// esquina de la caja; donde va, en pixeles fisicos, y algo que identifica su contenido.
pub struct Cover {
    pub list: DisplayList,
    pub at: Rect,
    key: u64,
}

impl<H: Host> Boxes<'_, H> {
    /// El `clip-path` de la caja de borde `r` de `node`. `None` si no recorta (tampoco un `url()`
    /// que no nombra un `<clipPath>`).
    pub fn clip_path(&mut self, st: &ComputedStyle, r: sillar_layout::Rect, node: Option<NodeId>) -> Option<Cut> {
        match &st.effects.clip_path {
            ClipPath::None => None,
            ClipPath::Shape(s, reference) => {
                let at = self.scaled(reference_box(st, r, *reference));
                Some(Cut { paths: vec![shape_path(s, at, self.s)], cover: None })
            }
            ClipPath::Url(url) => {
                let clip = url_clip(&self.v, &self.host.shaper(), self.doc, node?, url, (r.w, r.h))?;
                let at = self.scaled(r);
                if let Some(mut paths) = clip.paths() {
                    for q in paths.iter_mut().flat_map(|(p, _)| &mut p.points) {
                        *q = Point::new(at.x + q.x * self.s, at.y + q.y * self.s);
                    }
                    return Some(Cut { paths, cover: None });
                }
                let mut out = Builder::new();
                clip.draw(&mut out);
                let mut key = std::hash::DefaultHasher::new();
                (self.v.style_gen, self.doc.version(), node, &url.url, r.w.to_bits(), r.h.to_bits()).hash(&mut key);
                // Lo que deja ver puede salirse de la caja.
                let past = clip.bounds();
                let (w, h) = ((past.right() * self.s).clamp(at.w, FAR), (past.bottom() * self.s).clamp(at.h, FAR));
                Some(Cut { paths: Vec::new(), cover: Some(Cover { list: out.finish(), at: Rect::new(at.x, at.y, w, h), key: key.finish() }) })
            }
        }
    }

    /// Deja de lo pintado en la capa en curso solo lo que cubre `c`, y cierra la capa.
    pub fn uncover(&mut self, c: Cover) {
        self.rec.push_layer(1.0, sillar_gfx::BlendMode::DestinationIn, Vec::new());
        self.rec.embed(&c.list, c.at, (self.s, self.s), c.key);
        self.rec.pop();
        self.rec.pop();
    }
}

/// El `<clipPath>` que cita `url` para la caja de `node`, que mide `size`. Solo los del propio
/// documento.
fn url_clip(v: &Scene, shaper: &TextShaper, doc: &Document, node: NodeId, url: &UrlRef, size: (f32, f32)) -> Option<svg::Clip> {
    let id = url.url.trim().strip_prefix('#')?;
    svg::html_clip(doc, Some((v.styles, v.svg_hidden)), shaper, (node, id), size)
}

/// Si el punto `p` de la pintura cae donde deja ver el `clip-path` de la caja de `i`.
pub fn within(v: &Scene, shaper: &TextShaper, doc: &Document, i: &PaintItem, (x, y): (f32, f32)) -> bool {
    let Some(st) = v.layout.paint_style(i) else { return true };
    let r = i.rect;
    match &st.effects.clip_path {
        ClipPath::None => true,
        ClipPath::Shape(s, reference) => {
            let b = reference_box(st, r, *reference);
            let (path, rule) = shape_path(s, Rect::new(b.x, b.y, b.w, b.h), 1.0);
            svg::path_contains(&path, rule, Point::new(x, y))
        }
        ClipPath::Url(url) => {
            let node = v.layout.paint_source(i).map(|s| s.0);
            node.and_then(|n| url_clip(v, shaper, doc, n, url, (r.w, r.h))).is_none_or(|c| c.contains(Point::new(x - r.x, y - r.y)))
        }
    }
}

/// El trazado de una forma basica sobre la caja de referencia `r`, en pixeles a `k` por cada uno
/// de CSS.
fn shape_path(s: &BasicShape, r: Rect, k: f32) -> (Path, FillRule) {
    // Los porcentajes ya salen en pixeles; las longitudes hay que escalarlas.
    let len = |l: &sillar_css::LengthPercentage, base: f32| l.resolve(base / k) * k;
    let at = |p: &sillar_css::values::Point| Point::new(r.x + len(&p.x, r.w), r.y + len(&p.y, r.h));
    match s {
        BasicShape::Inset { sides, radii } => {
            let (t, rt, b, l) = (len(&sides[0], r.h), len(&sides[1], r.w), len(&sides[2], r.h), len(&sides[3], r.w));
            let q = Rect::new(r.x + l, r.y + t, (r.w - l - rt).max(0.0), (r.h - t - b).max(0.0));
            let radii = radii.as_ref().map_or(Radii::default(), |c| Radii([0, 1, 2, 3].map(|i| (len(&c[i].x, r.w).max(0.0), len(&c[i].y, r.h).max(0.0)))));
            (Path::rounded_rect(q, radii.normalized(&q)), FillRule::NonZero)
        }
        BasicShape::Circle { radius, at: c } => {
            let c = at(c);
            let d = [(c.x - r.x).abs(), (r.right() - c.x).abs(), (c.y - r.y).abs(), (r.bottom() - c.y).abs()];
            let rad = match radius {
                ShapeRadius::Length(l) => len(l, (r.w * r.w + r.h * r.h).sqrt() / std::f32::consts::SQRT_2),
                ShapeRadius::Extent(Extent::FarthestSide) => d.into_iter().fold(0.0, f32::max),
                ShapeRadius::Extent(_) => d.into_iter().fold(f32::MAX, f32::min),
            };
            (Path::ellipse(c, rad, rad), FillRule::NonZero)
        }
        BasicShape::Ellipse { x, y, at: c } => {
            let c = at(c);
            let one = |s: &ShapeRadius, a: f32, b: f32, base: f32| match s {
                ShapeRadius::Length(l) => len(l, base),
                ShapeRadius::Extent(Extent::FarthestSide) => a.max(b),
                ShapeRadius::Extent(_) => a.min(b),
            };
            let rx = one(x, (c.x - r.x).abs(), (r.right() - c.x).abs(), r.w);
            let ry = one(y, (c.y - r.y).abs(), (r.bottom() - c.y).abs(), r.h);
            (Path::ellipse(c, rx, ry), FillRule::NonZero)
        }
        BasicShape::Path { evenodd, data } => path_in(data, r, k, *evenodd),
        BasicShape::Shape(s) => path_in(&s.path(r.w / k, r.h / k), r, k, s.evenodd),
        BasicShape::Polygon { evenodd, points } => {
            let mut p = Path::new();
            for (i, (x, y)) in points.iter().enumerate() {
                let (x, y) = (r.x + len(x, r.w), r.y + len(y, r.h));
                if i == 0 {
                    p.move_to(x, y);
                } else {
                    p.line_to(x, y);
                }
            }
            p.close();
            (p, if *evenodd { FillRule::EvenOdd } else { FillRule::NonZero })
        }
    }
}

/// Unos datos de `path()`, en px de CSS desde la esquina de `r` y a la escala `k`.
fn path_in(data: &PathData, r: Rect, k: f32, evenodd: bool) -> (Path, FillRule) {
    let mut p = sillar_svg::path_from_data(data);
    for q in &mut p.points {
        *q = Point::new(r.x + q.x * k, r.y + q.y * k);
    }
    (p, if evenodd { FillRule::EvenOdd } else { FillRule::NonZero })
}
