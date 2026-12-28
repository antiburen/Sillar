//! El pegamento del motor con `sillar-svg` para un `<svg>` en linea ya colocado: donde cae en la
//! ventana lo de dentro, que hay bajo un punto y lo que preguntan los guiones del DOM de SVG. No
//! conoce el documento del motor: toma el documento, sus estilos y su layout.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod smil;
pub use smil::{Smil, is_animator};

use sillar_css::{ComputedStyle, StyleEngine};
use sillar_dom::{Document, Namespace, NodeId};
use sillar_gfx::{Point, Transform};
use sillar_layout::{Affine, Hit, Island, Layout, Part, Rect, StyleChange};
use sillar_svg::{ForeignPlace, Hidden, Resources};
use sillar_text::TextShaper;
use sillar_webapi_host::host as w;
use std::collections::HashMap;
use std::rc::Rc;

/// Pone cada `<foreignObject>` donde dice su `<svg>` y vuelve a colocar mientras cambie alguno
/// (los anidados se conocen al colocar el de fuera). Devuelve las cajas colocadas.
pub fn place_foreign(doc: &Document, styles: &StyleEngine, hidden: &Hidden, shaper: &TextShaper, layout: &mut Layout) -> u64 {
    let mut laid_out = 0;
    for _ in 0..=sillar_layout::limits::MAX_ISLAND_DEPTH {
        let found = layout.islands();
        // Cada `<svg>` se recorre una vez, tenga los que tenga.
        let mut places: HashMap<NodeId, HashMap<NodeId, ForeignPlace>> = HashMap::new();
        let mut changed = false;
        for (node, host, size) in found {
            let of = places
                .entry(host)
                .or_insert_with(|| sillar_svg::foreign_places(doc, Some((styles, hidden)), shaper, host, size).into_iter().map(|p| (p.node, p)).collect());
            if let Some(p) = of.get(&node) {
                let Transform { a, b, c, d, e, f } = p.matrix;
                changed |= layout.set_island(node, Island { width: p.width, height: p.height, matrix: Affine { a, b, c, d, e, f } });
            }
        }
        if !changed {
            break;
        }
        laid_out += layout.update(doc, styles, StyleChange::None).laid_out as u64;
    }
    laid_out
}

/// La pagina ya colocada.
pub struct Page<'a> {
    pub doc: &'a Document,
    pub styles: &'a StyleEngine,
    /// Los estilos de lo que no se dibuja donde esta (`<defs>`, lo que clonan los `<use>`).
    pub hidden: &'a Hidden,
    pub layout: &'a Layout,
    pub shaper: Rc<TextShaper>,
    pub resources: &'a dyn Resources,
}

/// El `<svg>` mas externo que contiene a un elemento y su caja de contenido.
struct Outer {
    root: NodeId,
    /// Desde la caja de borde hasta la de contenido.
    offset: (f32, f32),
    size: (f32, f32),
    zoom: f32,
}

/// Longitud en px de un valor resuelto como `12px`.
fn px(st: &ComputedStyle, property: &str) -> f32 {
    st.resolved_value(property).strip_suffix("px").and_then(|v| v.parse().ok()).map_or(0.0, |v: f32| v * st.zoom_factor())
}

/// De una caja de borde, la de relleno o la de contenido segun un estilo.
pub type BoxOf = fn(&ComputedStyle, Rect) -> Rect;

impl<'a> Page<'a> {
    fn styles_of(&self) -> Option<(&'a StyleEngine, &'a Hidden)> {
        Some((self.styles, self.hidden))
    }

    /// `None` si el `<svg>` mas externo no tiene caja.
    fn outer(&self, node: NodeId) -> Option<Outer> {
        let doc = self.doc;
        let (mut root, mut cur) = (node, node);
        while let Some(p) = doc.get(cur).and_then(|x| x.parent()) {
            if !doc.element(p).is_some_and(|e| e.namespace == Namespace::Svg) {
                break;
            }
            if doc.element(p).is_some_and(|e| e.name == *"svg") {
                root = p;
            }
            cur = p;
        }
        let border = self.layout.offset_rect(doc, root)?;
        let st = self.styles.style(root)?;
        let side = |s: &str| (px(&st, &format!("border-{s}-width")), px(&st, &format!("padding-{s}")));
        let ((bl, pl), (br, pr), (bt, pt), (bb, pb)) = (side("left"), side("right"), side("top"), side("bottom"));
        // Dentro, en unidades del lienzo: el `zoom` lo escala entero (css-viewport-1).
        let zoom = st.zoom_factor();
        let size = ((border.w - bl - br - pl - pr).max(0.0) / zoom, (border.h - bt - bb - pt - pb).max(0.0) / zoom);
        Some(Outer { root, offset: (bl + pl, bt + pt), size, zoom })
    }

    /// El tamano del `<svg>` de `node`, o nada si no tiene caja.
    fn size(&self, node: NodeId) -> (f32, f32) {
        self.outer(node).map_or((0.0, 0.0), |o| o.size)
    }

    /// De las coordenadas de `node`, que esta dentro de un `<svg>`, a las de la ventana: (`getCTM`,
    /// `getScreenCTM`).
    fn transforms(&self, node: NodeId) -> Option<(Transform, Transform)> {
        let o = self.outer(node)?;
        let (near, outer) = sillar_svg::ctm(self.doc, self.styles_of(), &self.shaper, node, o.size)?;
        let [a, b, c, d, e, f] = self.layout.client_transform(o.root)?;
        let screen = Transform::new(a, b, c, d, e, f).pre(&Transform::translate(o.offset.0, o.offset.1)).pre(&Transform::scale(o.zoom, o.zoom)).pre(&outer);
        Some((near, screen))
    }

    /// Caja en la ventana de un elemento de dentro de un `<svg>`, que no tiene caja de maquetado:
    /// la de su geometria ya transformada. `None` si no es uno o no se dibuja.
    pub fn client_rect(&self, node: NodeId) -> Option<Rect> {
        let doc = self.doc;
        let svg = |n: NodeId| doc.element(n).filter(|e| e.namespace == Namespace::Svg);
        let parent = |n: &NodeId| doc.get(*n).and_then(|x| x.parent()).filter(|p| svg(*p).is_some());
        svg(node)?;
        parent(&node)?;
        let apart = |n: NodeId| {
            let Some(e) = svg(n) else { return true };
            let name = e.name.as_str();
            matches!(
                &*name,
                "defs" | "symbol" | "clipPath" | "mask" | "marker" | "pattern" | "linearGradient" | "radialGradient" | "filter" | "title" | "desc" | "metadata"
            ) || e.attr("display").is_some_and(|d| d.trim() == "none")
                || self.styles.style(n).is_some_and(|s| s.layout.display == sillar_css::values::Display::None)
        };
        if std::iter::successors(Some(node), parent).any(apart) {
            return None;
        }
        let o = self.outer(node)?;
        // Sin nada que dibujar (un `<g>` vacio), un punto en el origen.
        let b = sillar_svg::geometry(doc, self.styles_of(), &self.shaper, node, o.size, None, Some(self.resources))?.bbox.unwrap_or_default();
        let screen = self.transforms(node)?.1;
        let corners = [(b.x, b.y), (b.x + b.w, b.y), (b.x, b.y + b.h), (b.x + b.w, b.y + b.h)].map(|(x, y)| screen.apply(Point::new(x, y)));
        let (xs, ys) = (corners.map(|p| p.x), corners.map(|p| p.y));
        let low = |a: [f32; 4]| a.into_iter().fold(f32::MAX, f32::min);
        let high = |a: [f32; 4]| a.into_iter().fold(f32::MIN, f32::max);
        Some(Rect::new(low(xs), low(ys), high(xs) - low(xs), high(ys) - low(ys)))
    }

    pub fn geometry(&self, node: NodeId, at: Option<f64>) -> Option<w::SvgGeometry> {
        let at = at.map(|a| a as f32);
        let g = sillar_svg::geometry(self.doc, self.styles_of(), &self.shaper, node, self.size(node), at, Some(self.resources))?;
        let r = |b: sillar_gfx::Rect| w::Rect { x: f64::from(b.x), y: f64::from(b.y), width: f64::from(b.w), height: f64::from(b.h) };
        Some(w::SvgGeometry { bbox: g.bbox.map(r), length: f64::from(g.length), point: g.point.map(|p| (f64::from(p.x), f64::from(p.y))) })
    }

    pub fn point_in(&self, node: NodeId, at: (f64, f64), stroke: bool) -> bool {
        let at = Point::new(at.0 as f32, at.1 as f32);
        sillar_svg::point_in(self.doc, self.styles_of(), &self.shaper, node, self.size(node), at, stroke, Some(self.resources))
    }

    pub fn text(&self, node: NodeId) -> Vec<w::SvgChar> {
        let Some(o) = self.outer(node) else { return Vec::new() };
        let chars = sillar_svg::text_chars(self.doc, self.styles_of(), &self.shaper, node, o.size).unwrap_or_default();
        let pt = |p: Point| (f64::from(p.x), f64::from(p.y));
        chars
            .into_iter()
            .map(|c| w::SvgChar {
                start: pt(c.start),
                end: pt(c.end),
                extent: w::Rect { x: f64::from(c.extent.x), y: f64::from(c.extent.y), width: f64::from(c.extent.w), height: f64::from(c.extent.h) },
                rotate: f64::from(c.rotate),
                advance: f64::from(c.advance),
                trailing: c.trailing,
            })
            .collect()
    }

    pub fn text_span(&self, node: NodeId, from: usize, count: usize) -> Option<((NodeId, u32), (NodeId, u32))> {
        let o = self.outer(node)?;
        sillar_svg::text_span(self.doc, self.styles_of(), &self.shaper, node, o.size, from, count)
    }

    /// `getCTM` y `getScreenCTM`.
    pub fn ctm(&self, node: NodeId) -> Option<(w::Matrix2d, w::Matrix2d)> {
        self.styles.style(node)?;
        let (near, screen) = self.transforms(node)?;
        let m = |t: Transform| [t.a, t.b, t.c, t.d, t.e, t.f].map(f64::from);
        Some((m(near), m(screen)))
    }

    /// Ancho, alto y letra con los que se resuelven las longitudes relativas de `node`.
    pub fn viewport(&self, node: NodeId) -> (f64, f64, f64) {
        let found = sillar_svg::viewport_of(self.doc, self.styles_of(), &self.shaper, node, self.size(node));
        found.map_or((0.0, 0.0, 16.0), |((w, h), em)| (f64::from(w), f64::from(h), f64::from(em)))
    }

    /// Afina lo que encontro el layout: si el punto cae en un `<svg>` en linea, el elemento de SVG
    /// que hay debajo (o el propio `<svg>` si no hay ninguno).
    pub fn refine(&self, h: Hit, padding_box: BoxOf, content_box: BoxOf) -> Hit {
        if h.scrollbar || h.part != Part::Element || !self.doc.element(h.element).is_some_and(|e| e.namespace == Namespace::Svg && e.name == *"svg") {
            return h;
        }
        let Some(st) = self.styles.style(h.element) else { return h };
        // El contenido se pinta en la caja de contenido; el punto viene respecto a la de borde.
        // Caja de relleno respecto a la de borde; el relleno (`padding`) sale de la diferencia entre
        // las cajas de relleno y de contenido de una caja cualquiera con ese estilo.
        let pb = self.layout.client_rect(h.element);
        let probe = Rect::new(0.0, 0.0, pb.w, pb.h);
        let (outer, inner) = (padding_box(&st, probe), content_box(&st, probe));
        let (w, ht) = ((pb.w - (outer.w - inner.w)).max(0.0), (pb.h - (outer.h - inner.h)).max(0.0));
        let (x, y) = (h.x - pb.x - (inner.x - outer.x), h.y - pb.y - (inner.y - outer.y));
        let k = st.zoom_factor().recip();
        match sillar_svg::hit_test(self.doc, self.styles_of(), &self.shaper, h.element, w * k, ht * k, x * k, y * k, Some(self.resources)) {
            Some(n) => Hit { node: n, element: n, ..h },
            None => h,
        }
    }
}
