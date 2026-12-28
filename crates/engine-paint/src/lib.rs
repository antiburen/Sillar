//! Lo que se pinta de una caja alrededor de su contenido: sombras, fondos, bordes, contornos,
//! mascaras y recortes. No conoce la vista del motor: toma el documento, sus estilos y su layout,
//! y pide al anfitrion lo que hace falta de la pagina.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod border_image;
mod boxes;
mod clip;
mod gradient;
mod near;
/// Lo de `sillar-svg` que usan los recortes, las mascaras y las imagenes.
mod svg {
    pub(crate) use sillar_svg::{Clip, Pictures, SvgSize, html_clip, html_mask, path_contains};
}
mod util {
    pub(crate) use super::color;
}

pub use border_image::outsets;
pub use boxes::{border_style, content_box, content_radii, inner_radii, mask_is_clip, outer_radii, padding_box};
pub use clip::{Cover, Cut, within};
pub use gradient::gradient_alpha;
pub use near::{Near, Skipper, reach};

use sillar_compose::display::Recorder;
use sillar_css::values::{BlendMode as CssBlend, ImageRendering, UrlRef};
use sillar_css::{AbsColor, ComputedStyle, StyleEngine, VisitedColors};
use sillar_dom::{Document, NodeId};
use sillar_gfx::{BlendMode, Color, GlyphInstance, Image as Bitmap, ImageQuality, Rect};
use sillar_layout::Layout;
use sillar_svg::{Hidden, Resources};
use sillar_text::{Font, ShapedRun, TextShaper};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use svg::SvgSize;

/// Lado maximo de las coordenadas que se envian al rasterizador.
pub const FAR: f32 = 1e6;
/// Capas de fondo, mascaras y sombras por caja.
pub const MAX_LAYERS: usize = 32;
/// Copias de una imagen de fondo que se dibujan una a una.
pub const MAX_TILES: usize = 4096;

/// Mosaicos de las imagenes de fondo pequenas: por imagen y copias, la original (para saber que
/// sigue viva) y el mosaico.
pub type Mosaics = HashMap<(usize, u32, u32), (Arc<Bitmap>, Arc<Bitmap>)>;

/// Lo que se pide a la pagina mientras se pinta.
pub trait Host {
    /// Imagen de una hoja de estilo: (clave, tamano natural), si ya esta lista.
    fn style_image(&mut self, u: &UrlRef) -> Option<(Rc<str>, SvgSize)>;
    /// Bitmap de una imagen para dibujarla entera en un hueco de ese tamano.
    fn bitmap(&mut self, key: &str, w: f32, h: f32) -> Option<Arc<Bitmap>>;
    /// Colores de enlace visitado del elemento. Solo se usan para pintar.
    fn visited(&self, n: NodeId) -> Option<VisitedColors>;
    /// Para el texto de un `<mask>` o un `<clipPath>`.
    fn shaper(&self) -> Rc<TextShaper>;
    /// Lo que un `<mask>` toma de la pagina.
    fn resources(&self) -> &dyn Resources;
}

/// Los estilos y el layout de la pagina.
#[derive(Clone, Copy)]
pub struct Scene<'a> {
    pub layout: &'a Layout,
    pub styles: &'a StyleEngine,
    /// Lo que los estilos ocultan dentro de cada `<svg>`.
    pub svg_hidden: &'a Hidden,
    /// Cuenta los cambios de estilo.
    pub style_gen: u64,
}

/// Con que se pintan las cajas.
pub struct Boxes<'a, H: Host> {
    pub v: Scene<'a>,
    pub doc: &'a Document,
    pub rec: &'a mut Recorder,
    /// Pixeles fisicos por px CSS.
    pub s: f32,
    /// Tamano del viewport en px CSS.
    pub viewport: (f32, f32),
    pub mosaics: &'a mut Mosaics,
    pub host: H,
}

impl<H: Host> Boxes<'_, H> {
    fn snap(&self, r: sillar_layout::Rect) -> Rect {
        snap(self.s, r)
    }

    fn scaled(&self, r: sillar_layout::Rect) -> Rect {
        scaled(self.s, r)
    }

    fn line(&self, w: f32) -> f32 {
        line(self.s, w)
    }

    fn visited(&self, n: NodeId) -> Option<VisitedColors> {
        self.host.visited(n)
    }

    fn style_image(&mut self, u: &UrlRef) -> Option<(Rc<str>, SvgSize)> {
        self.host.style_image(u)
    }

    fn bitmap(&mut self, key: &str, w: f32, h: f32) -> Option<Arc<Bitmap>> {
        self.host.bitmap(key, w, h)
    }
}

/// Rectangulo en pixeles fisicos, a `s` por px CSS, ajustado a la rejilla.
pub fn snap(s: f32, r: sillar_layout::Rect) -> Rect {
    let f = |v: f32| (v * s).clamp(-FAR, FAR).round();
    Rect::from_ltrb(f(r.x), f(r.y), f(r.right()), f(r.bottom()))
}

/// Como [`snap`], sin ajustar.
pub fn scaled(s: f32, r: sillar_layout::Rect) -> Rect {
    let f = |v: f32| (v * s).clamp(-FAR, FAR);
    Rect::from_ltrb(f(r.x), f(r.y), f(r.right()), f(r.bottom()))
}

/// Grosor de un borde en pixeles enteros, de al menos uno.
pub fn line(s: f32, w: f32) -> f32 {
    if w <= 0.0 { 0.0 } else { (w * s + 0.01).floor().max(1.0) }
}

/// Dibuja un tramo ya formado a tamano CSS, con el origen de su linea base en px CSS.
pub fn draw_run(rec: &mut Recorder, font: &Font, run: &ShapedRun, x: f32, baseline: f32, s: f32, color: Color) {
    let (mut pen, by) = (x * s, (baseline * s).round());
    let mut v = Vec::with_capacity(run.glyphs.len());
    for g in &run.glyphs {
        v.push(GlyphInstance { id: g.id, x: pen + g.x_offset * s, y: by + g.y_offset * s });
        pen += g.x_advance * s;
    }
    let m = &run.metrics;
    let area = Rect::new(x * s, by - m.ascent * s, pen - x * s, (m.ascent + m.descent) * s);
    rec.glyphs(font, run.size * s, run.synthesis, color, v, area);
}

/// El color de un estilo, ya resuelto, como lo quiere la pintura.
pub fn color(c: AbsColor) -> Color {
    let [r, g, b, a] = c.to_rgba8();
    Color::rgba(r, g, b, a)
}

/// Como se amplia una imagen (`image-rendering`).
pub fn quality(st: &ComputedStyle) -> ImageQuality {
    match st.inherited.image_rendering {
        ImageRendering::Pixelated | ImageRendering::CrispEdges => ImageQuality::Pixelated,
        _ => ImageQuality::High,
    }
}

/// La imagen entera.
pub fn whole(b: &Bitmap) -> Rect {
    Rect::new(0.0, 0.0, b.width as f32, b.height as f32)
}

pub fn blend_mode(m: CssBlend) -> BlendMode {
    use CssBlend as B;
    match m {
        B::Normal | B::PlusDarker => BlendMode::Normal,
        B::Multiply => BlendMode::Multiply,
        B::Screen => BlendMode::Screen,
        B::Overlay => BlendMode::Overlay,
        B::Darken => BlendMode::Darken,
        B::Lighten => BlendMode::Lighten,
        B::ColorDodge => BlendMode::ColorDodge,
        B::ColorBurn => BlendMode::ColorBurn,
        B::HardLight => BlendMode::HardLight,
        B::SoftLight => BlendMode::SoftLight,
        B::Difference => BlendMode::Difference,
        B::Exclusion => BlendMode::Exclusion,
        B::Hue => BlendMode::Hue,
        B::Saturation => BlendMode::Saturation,
        B::Color => BlendMode::Color,
        B::Luminosity => BlendMode::Luminosity,
        B::PlusLighter => BlendMode::PlusLighter,
    }
}
