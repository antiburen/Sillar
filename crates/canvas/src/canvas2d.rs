//! Lienzo del contexto 2D de `canvas` sobre el rasterizador de `sillar-gfx`.
//!
//! Cada orden se rasteriza con `sillar-gfx` en una capa del tamano de su caja (la parte que cae en
//! el lienzo) y se compone sobre los pixeles del lienzo con la operacion de composicion, el
//! alfa global, el recorte, la sombra y los filtros. Los pixeles viven en una `Image` de
//! `sillar-gfx`: la instantanea que se pinta en la pagina la comparte sin copiarla, y solo si se
//! vuelve a dibujar mientras la pagina aun la usa se copia una vez.
//!
//! Sin `unsafe`; los buffers temporales se acotan al lienzo.

use crate::mix::{self, Mix, Rows};
use sillar_gfx::blend::{apply_color_filter, blend_solid, blend_solid_mask, blur};
use sillar_gfx::path::stroke_polygons;
use sillar_gfx::{
    Builder, Color, FillRule, Filter, GlyphInstance, Gradient, Image, ImageQuality, LineCap, LineJoin, Paint, Path, Piece, Point, Rect, Renderer, Stroke,
    Transform,
};
use sillar_text::font::OutlineSink;
use sillar_text::raster::Rasterizer;
use sillar_text::{Caps, FamilyName, FontDb, FontQuery, FontStyle, TextShaper, TextStyle};
use sillar_webapi_host::canvas_api as w;
use std::sync::{Arc, PoisonError, RwLock};
use textcache::Fonts;

/// Desenfoque maximo (desviacion tipica) de sombras y filtros.
const MAX_SIGMA: f32 = 100.0;
/// Lo que la capa de un dibujo con filtros puede salirse del lienzo por cada lado.
const FILTER_MARGIN: f32 = 1024.0;
/// Baldosas maximas para pintar un patron.
const MAX_TILES: usize = 16_384;
/// Pixeles de una capa por cada hilo mas que la pinta. Las ordenes de un lienzo son muchas,
/// pequenas y seguidas: con el equipo ocupado, esperar a los hilos de cada una las hacia diez
/// veces mas lentas.
const PIXELS_PER_THREAD: i64 = 1_000_000;
/// Caja a partir de la cual un relleno con degradado o patron va en una capa entera, que si puede
/// pintarse con varios hilos.
const BIG_FILL: f32 = 1_500_000.0;

/// Lo que comparten los lienzos de una pagina (o de un worker).
#[doc(hidden)] // interno de sillar-engine
pub struct CanvasKit {
    renderer: Arc<Renderer>,
    /// Cambia cuando cambian las fuentes del documento (ver [`CanvasKit::set_fonts`]).
    fonts: RwLock<Arc<Fonts>>,
}

fn fonts_of(db: Arc<FontDb>) -> Arc<Fonts> {
    Arc::new(Fonts::new(TextShaper::new(db, 1 << 20)))
}

impl CanvasKit {
    pub fn new(fonts: Arc<FontDb>) -> Arc<CanvasKit> {
        let mut renderer = Renderer::new(sillar_gfx::RenderOptions::default(), 2 << 20, 1 << 20);
        renderer.set_pixels_per_thread(PIXELS_PER_THREAD);
        Arc::new(CanvasKit { renderer: Arc::new(renderer), fonts: RwLock::new(fonts_of(fonts)) })
    }

    /// Otro con las mismas fuentes y caches, cuyo [`CanvasKit::set_fonts`] solo le cambia a el:
    /// el de un worker, que puede cargar las suyas. No cuesta memoria hasta que lo hace.
    pub fn fork(&self) -> Arc<CanvasKit> {
        Arc::new(CanvasKit { renderer: self.renderer.clone(), fonts: RwLock::new(self.current_fonts()) })
    }

    /// Las fuentes con las que se mide y se pinta a partir de ahora; lo ya pintado no cambia.
    pub fn set_fonts(&self, fonts: Arc<FontDb>) {
        *self.fonts.write().unwrap_or_else(PoisonError::into_inner) = fonts_of(fonts);
    }

    fn current_fonts(&self) -> Arc<Fonts> {
        self.fonts.read().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// Lienzo de pixeles BGRA premultiplicados.
#[doc(hidden)] // interno de sillar-engine
pub struct GfxCanvas {
    kit: Arc<CanvasKit>,
    image: Option<Arc<Image>>,
    width: u32,
    height: u32,
    /// En las pruebas, componer como antes de `mix` y sin atajos, para comparar.
    #[cfg(test)]
    old_way: bool,
    /// En las pruebas, dar al texto todo el lienzo como caja.
    #[cfg(test)]
    whole_text_box: bool,
}

impl GfxCanvas {
    pub fn new(kit: Arc<CanvasKit>) -> GfxCanvas {
        GfxCanvas {
            kit,
            image: None,
            width: 0,
            height: 0,
            #[cfg(test)]
            old_way: false,
            #[cfg(test)]
            whole_text_box: false,
        }
    }

    fn old_way(&self) -> bool {
        #[cfg(test)]
        return self.old_way;
        #[cfg(not(test))]
        false
    }

    /// Pixeles para escribir: se copian solo si la pagina aun usa la instantanea anterior.
    fn pixels(&mut self) -> Option<&mut [u8]> {
        let img = self.image.as_mut()?;
        let unique = Arc::get_mut(img).is_some_and(|i| Arc::get_mut(&mut i.data).is_some());
        if !unique {
            let copy = Image::new(img.width, img.height, img.data.to_vec())?;
            *img = copy;
        }
        Image::recycle(img)
    }
}

fn color(c: [u8; 4]) -> Color {
    Color::rgba(c[0], c[1], c[2], c[3])
}

fn matrix(m: &w::Matrix) -> Transform {
    Transform::new(m[0] as f32, m[1] as f32, m[2] as f32, m[3] as f32, m[4] as f32, m[5] as f32)
}

fn gfx_path(p: &w::CanvasPath) -> Path {
    let mut out = Path::new();
    let mut i = 0;
    for v in &p.verbs {
        let pt = |k: usize| p.points.get(i + k).copied().unwrap_or([0.0, 0.0]);
        match v {
            w::PathVerb::Move => {
                out.move_to(pt(0)[0], pt(0)[1]);
                i += 1;
            }
            w::PathVerb::Line => {
                out.line_to(pt(0)[0], pt(0)[1]);
                i += 1;
            }
            w::PathVerb::Quad => {
                out.quad_to(pt(0)[0], pt(0)[1], pt(1)[0], pt(1)[1]);
                i += 2;
            }
            w::PathVerb::Cubic => {
                out.cubic_to(pt(0)[0], pt(0)[1], pt(1)[0], pt(1)[1], pt(2)[0], pt(2)[1]);
                i += 3;
            }
            w::PathVerb::Close => {
                out.close();
            }
        }
    }
    out
}

/// Trazado en pixeles del lienzo llevado al espacio de usuario de `m`.
fn to_user(p: &w::CanvasPath, m: &w::Matrix) -> Option<w::CanvasPath> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    let (e, f) = (-(a * m[4] + c * m[5]), -(b * m[4] + d * m[5]));
    let points = p.points.iter().map(|q| {
        let (x, y) = (q[0] as f64, q[1] as f64);
        [(a * x + c * y + e) as f32, (b * x + d * y + f) as f32]
    });
    Some(w::CanvasPath { verbs: p.verbs.clone(), points: points.collect() })
}

fn gfx_stroke(s: &w::StrokeStyle) -> Stroke {
    Stroke {
        width: s.width,
        cap: [LineCap::Butt, LineCap::Round, LineCap::Square][s.cap.min(2) as usize],
        join: [LineJoin::Miter, LineJoin::Round, LineJoin::Bevel][s.join.min(2) as usize],
        miter_limit: s.miter_limit,
        dashes: s.dashes.clone(),
        dash_offset: s.dash_offset,
    }
}

fn gradient(g: &w::GradientSpec) -> Option<Paint> {
    if g.stops.is_empty() {
        return None;
    }
    let stops: Vec<(f32, Color)> = g.stops.iter().map(|s| (s.0, color(s.1))).collect();
    let kind = match g.shape {
        w::GradientShape::Linear { x0, y0, x1, y1 } => {
            if x0 == x1 && y0 == y1 {
                return None;
            }
            sillar_gfx::list::GradientKind::Linear { start: Point::new(x0, y0), end: Point::new(x1, y1) }
        }
        w::GradientShape::Radial { x0, y0, r0, x1, y1, r1 } => {
            if x0 == x1 && y0 == y1 && r0 == r1 {
                return None;
            }
            sillar_gfx::list::GradientKind::Radial { c0: Point::new(x0, y0), r0, c1: Point::new(x1, y1), r1 }
        }
        w::GradientShape::Conic { angle, x, y } => {
            let a = angle.to_degrees() + 90.0;
            sillar_gfx::list::GradientKind::Conic { center: Point::new(x, y), start_angle: a, end_angle: a + 360.0 }
        }
    };
    let spread = if matches!(g.shape, w::GradientShape::Conic { .. }) { sillar_gfx::list::Spread::Repeat } else { sillar_gfx::list::Spread::Pad };
    Some(Paint::Gradient(Arc::new(Gradient { kind, stops, spread, transform: Transform::IDENTITY, premultiplied: false })))
}

/// Imagen de `sillar-gfx` sobre los pixeles de un `Bitmap` (sin copia).
#[doc(hidden)] // interno de sillar-engine
pub fn image_of(b: &w::Bitmap) -> Option<Arc<Image>> {
    Image::from_shared(b.width, b.height, b.data.clone())
}

/// Caja entera (x0, y0, x1, y1) dentro del lienzo.
type Area = (i32, i32, i32, i32);

/// El rectangulo de lados rectos que rellena `path`, si es uno (como los de `fillRect` y
/// `rect`): izquierda, arriba, derecha y abajo en pixeles del lienzo.
fn axis_rect(path: &w::CanvasPath) -> Option<[f32; 4]> {
    use w::PathVerb as V;
    let ([V::Move, V::Line, V::Line, V::Line, V::Close] | [V::Move, V::Line, V::Line, V::Line, V::Close, V::Move]) = path.verbs.as_slice() else {
        return None;
    };
    let &[a, b, c, d] = path.points.first_chunk::<4>()?;
    let flat_first = a[1] == b[1] && b[0] == c[0] && c[1] == d[1] && d[0] == a[0];
    let upright_first = a[0] == b[0] && b[1] == c[1] && c[0] == d[0] && d[1] == a[1];
    // Lejos de este limite las sumas de enteros en `f32` son exactas.
    ([a, b, c, d].iter().flatten().all(|v| v.abs() < 1_000_000.0) && (flat_first || upright_first))
        .then(|| [a[0].min(c[0]), a[1].min(c[1]), a[0].max(c[0]), a[1].max(c[1])])
}

/// Los pixeles de `r`, si sus lados caen en el borde de un pixel.
fn whole_pixels(r: [f32; 4]) -> Option<Area> {
    r.iter().all(|v| v.fract() == 0.0).then(|| (r[0] as i32, r[1] as i32, r[2] as i32, r[3] as i32))
}

/// Si al pasar `r` por el espacio de usuario y volver no hay redondeos: el rasterizador recibe
/// justo lo que dice `axis_rect`.
fn exact_transform(m: &w::Matrix, r: [f32; 4]) -> bool {
    let scale = |v: f64| [1.0, 2.0, 4.0].contains(&v.abs());
    let shift = |v: f64| v.fract() == 0.0 && v.abs() < 1_000_000.0;
    let back = |v: f32, s: f64, t: f64| ((f64::from(v) - t) / s) as f32 * s as f32 + t as f32 == v;
    scale(m[0])
        && m[1] == 0.0
        && m[2] == 0.0
        && scale(m[3])
        && shift(m[4])
        && shift(m[5])
        && back(r[0], m[0], m[4])
        && back(r[2], m[0], m[4])
        && back(r[1], m[3], m[5])
        && back(r[3], m[3], m[5])
}

fn area_of(r: Rect, w: u32, h: u32) -> Option<Area> {
    if !r.x.is_finite() || !r.y.is_finite() || !r.w.is_finite() || !r.h.is_finite() {
        return Some((0, 0, w as i32, h as i32));
    }
    let x0 = r.x.floor().max(0.0) as i32;
    let y0 = r.y.floor().max(0.0) as i32;
    let x1 = (r.x + r.w).ceil().min(w as f32) as i32;
    let y1 = (r.y + r.h).ceil().min(h as f32) as i32;
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
}

fn intersect(a: Area, b: Area) -> Option<Area> {
    let r = (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3));
    (r.2 > r.0 && r.3 > r.1).then_some(r)
}

/// La capa que hay que dibujar para desenfocar `area`: hasta `m` pixeles mas por cada lado, y
/// solo hasta donde llega `shape`. Sin recorte del lienzo es la propia `area`.
fn with_margin(area: Area, m: i32, shape: Rect) -> Area {
    let grown = (area.0 - m, area.1 - m, area.2 + m, area.3 + m);
    if m == 0 || !shape.is_finite() {
        return grown;
    }
    let edge = |v: f32| v.clamp(-1e9, 1e9) as i32;
    let reach = (edge(shape.x.floor()), edge(shape.y.floor()), edge((shape.x + shape.w).ceil()), edge((shape.y + shape.h).ceil()));
    intersect(grown, reach).map_or(area, |r| (r.0.min(area.0), r.1.min(area.1), r.2.max(area.2), r.3.max(area.3)))
}

/// La parte `area` de una capa de cuatro bytes por pixel que cubre `from`, que la contiene.
fn crop(layer: &[u8], from: Area, area: Area) -> Vec<u8> {
    let row = (from.2 - from.0) as usize * 4;
    let (at, len) = ((area.0 - from.0) as usize * 4, (area.2 - area.0) as usize * 4);
    let rows = layer.chunks_exact(row).skip((area.1 - from.1) as usize).take((area.3 - area.1) as usize);
    // Fila a fila de una vez: byte a byte costaba mas que el desenfoque que la precede.
    let mut out = Vec::with_capacity(len * (area.3 - area.1) as usize);
    rows.for_each(|r| out.extend_from_slice(&r[at..at + len]));
    out
}

/// Los operadores que tambien cambian lo que queda fuera de la forma dibujada.
fn unbounded(op: w::CompositeOp) -> bool {
    use w::CompositeOp as C;
    matches!(op, C::SourceIn | C::SourceOut | C::DestinationIn | C::DestinationAtop | C::Copy)
}

/// Un trozo de imagen que cae pixel a pixel sobre el lienzo.
#[derive(Clone, Copy)]
struct Copy1To1 {
    /// Primer pixel de la imagen.
    from: (i32, i32),
    /// Donde cae en el lienzo (puede quedar fuera).
    at: (i32, i32),
    size: (i32, i32),
}

/// Si `drawImage` solo desplaza pixeles enteros de dentro de la imagen.
fn copy_1_to_1(t: &Transform, src: [f32; 4], dst: [f32; 4], image: &Image) -> Option<Copy1To1> {
    // Lejos de este limite las sumas de enteros en `f32` son exactas.
    let whole = |v: f32| (v.fract() == 0.0 && v.abs() < 1_000_000.0).then_some(v as i32);
    if [t.a, t.b, t.c, t.d] != [1.0, 0.0, 0.0, 1.0] || [src[2], src[3]] != [dst[2], dst[3]] {
        return None;
    }
    let from = (whole(src[0])?, whole(src[1])?);
    let size = (whole(src[2])?, whole(src[3])?);
    let at = (whole(dst[0])? + whole(t.e)?, whole(dst[1])? + whole(t.f)?);
    let inside = |from: i32, size: i32, len: u32| from >= 0 && size > 0 && i64::from(from) + i64::from(size) <= i64::from(len);
    (inside(from.0, size.0, image.width) && inside(from.1, size.1, image.height)).then_some(Copy1To1 { from, at, size })
}

/// Sumidero de contornos de glifos a un `Path` de `sillar-gfx`, ya colocado.
struct GlyphPath<'a> {
    path: &'a mut Path,
    scale: f32,
    x: f32,
    y: f32,
    /// La inclinacion simulada, la misma que en la pagina.
    skew: f32,
}
impl GlyphPath<'_> {
    /// El punto `(x, y)` de la fuente, con `y` hacia arriba, en el lienzo.
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + (x + self.skew * y) * self.scale, self.y - y * self.scale)
    }
}
impl OutlineSink for GlyphPath<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.at(x, y);
        self.path.move_to(p.0, p.1);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.at(x, y);
        self.path.line_to(p.0, p.1);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (c, p) = (self.at(x1, y1), self.at(x, y));
        self.path.quad_to(c.0, c.1, p.0, p.1);
    }
    fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, p) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.path.cubic_to(a.0, a.1, b.0, b.1, p.0, p.1);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

fn text_style(f: &w::FontSpec) -> TextStyle {
    let style = match (f.italic, f.oblique) {
        (true, _) => FontStyle::Italic,
        (_, true) => FontStyle::Oblique,
        _ => FontStyle::Normal,
    };
    TextStyle {
        families: f.families.iter().map(|s| FamilyName::parse(s)).collect(),
        size: f.size,
        query: FontQuery { weight: f.weight, stretch: f.stretch, style, ..Default::default() },
        features: Vec::new(),
        variations: Vec::new(),
        letter_spacing: f.letter_spacing,
        word_spacing: f.word_spacing,
        lang: f.lang.clone(),
        size_adjust: None,
        caps: match f.caps.as_str() {
            "small-caps" => Caps::Small,
            "all-small-caps" => Caps::AllSmall,
            "petite-caps" => Caps::Petite,
            "all-petite-caps" => Caps::AllPetite,
            "unicase" => Caps::Unicase,
            "titling-caps" => Caps::Titling,
            _ => Caps::Normal,
        },
        synthetic_caps: true,
    }
}

/// Texto con forma: tramos en orden visual con su desplazamiento horizontal.
struct Laid {
    runs: Vec<(sillar_text::ShapedRun, f32)>,
    width: f32,
    /// El alto y el bajo de la fuente, en pixeles enteros como los da Chrome.
    ascent: f32,
    descent: f32,
    em_ascent: f32,
}

fn lay_out(shaper: &TextShaper, text: &str, font: &w::FontSpec, rtl: bool) -> Laid {
    let style = text_style(font);
    let (_, mut runs) = shaper.shape_paragraph(text, &style, Some(rtl as u8));
    // Orden visual sencillo: los tramos de nivel impar se invierten respecto a la base.
    if rtl {
        runs.reverse();
    }
    let mut x = 0.0;
    let mut out = Vec::with_capacity(runs.len());
    for r in runs {
        let wd = r.width;
        out.push((r, x));
        x += wd;
    }
    let m = shaper.metrics(&style);
    Laid { runs: out, width: x, ascent: m.ascent.round(), descent: m.descent.round(), em_ascent: m.em_ascent }
}

/// Desplazamiento vertical de la linea base alfabetica respecto a la pedida.
fn baseline_shift(b: w::TextBaseline, laid: &Laid, size: f32) -> f32 {
    let (em_a, em_d) = (laid.em_ascent, size - laid.em_ascent);
    match b {
        w::TextBaseline::Top => em_a,
        w::TextBaseline::Hanging => laid.ascent * 0.8,
        w::TextBaseline::Middle => (em_a - em_d) / 2.0,
        w::TextBaseline::Alphabetic => 0.0,
        w::TextBaseline::Ideographic => -laid.descent,
        w::TextBaseline::Bottom => -em_d,
    }
}

/// Solo los glifos en PNG de un tramo, que no tienen contorno que rellenar ni trazar.
fn draw_pictures(b: &mut Builder, run: &sillar_text::ShapedRun, x0: f32, ink: Color) {
    let (mut x, mut y) = (x0, 0.0);
    let mut found = Vec::new();
    for g in &run.glyphs {
        if run.font.bitmap_glyph(g.id, run.size).is_some() {
            found.push(GlyphInstance { id: g.id, x: x + g.x_offset, y: y + g.y_offset });
        }
        x += g.x_advance;
        y += g.y_advance;
    }
    if !found.is_empty() {
        b.glyphs(&run.font, run.size, ink, found);
    }
}

/// Contornos del texto colocado en (0, 0) = origen de la linea base. `embolden`: engordados donde
/// falta la negrita; para rellenar, no para trazar, que ensenaria las copias.
fn text_outline(laid: &Laid, embolden: bool) -> Path {
    let mut path = Path::new();
    for (run, x0) in &laid.runs {
        let upem = run.font.units_per_em().max(1) as f32;
        let scale = run.size / upem;
        let mut x = *x0;
        for g in &run.glyphs {
            let skew = if run.synthesis.italic { sillar_text::SYNTHETIC_SLANT } else { 0.0 };
            for dx in sillar_text::synthetic_bold_offsets(embolden && run.synthesis.bold, run.size) {
                let mut sink = GlyphPath { path: &mut path, scale, x: x + g.x_offset + dx, y: g.y_offset, skew };
                run.font.outline(g.id, &mut sink);
            }
            x += g.x_advance;
        }
    }
    path
}

impl GfxCanvas {
    /// `bounds` mas lo que ocupan los glifos de color, que no salen de su contorno: la caja de su
    /// mapa de bits donde el rasterizador lo va a poner.
    fn with_colour_glyphs(&self, mut bounds: Rect, laid: &Laid, tt: &Transform, colour: Color) -> Rect {
        // Girado, deformado o enorme se pinta como contorno.
        let upright = tt.b == 0.0 && tt.c == 0.0 && tt.a > 0.0 && (tt.a - tt.d).abs() < 1e-4;
        for (run, x0) in &laid.runs {
            let size = run.size * tt.a;
            let painted = upright && size <= sillar_text::glyph::MAX_GLYPH_PX;
            if !run.font.has_color_glyphs() || !painted && !run.font.has_bitmap_glyphs() {
                continue;
            }
            let (mut x, mut y) = (*x0, 0.0);
            for g in &run.glyphs {
                // La caja de un PNG la dicen sus metricas, este como este puesto.
                if let Some(png) = run.font.bitmap_glyph(g.id, size) {
                    let (bx, by, w, h) = png.rect(run.size);
                    bounds = bounds.union(&tt.map_rect(&Rect::new(x + g.x_offset + bx, y + g.y_offset + by, w, h)));
                } else if painted
                    && run.font.is_color_glyph(g.id)
                    && let Some(b) = self.kit.renderer.color_glyphs.get(&run.font, g.id, size, colour)
                {
                    let (dx, dy) = tt.apply_xy(x + g.x_offset, y + g.y_offset);
                    let at = Rect::new(dx.round() + b.left as f32, dy.round() + b.top as f32, b.width as f32, b.height as f32);
                    bounds = bounds.union(&at);
                }
                x += g.x_advance;
                y += g.y_advance;
            }
        }
        bounds
    }

    /// Lista de dibujo de una orden, en coordenadas del lienzo desplazadas a la capa.
    fn render_layer(&self, area: Area, items: impl FnOnce(&mut Builder)) -> Vec<u8> {
        let (w, h) = ((area.2 - area.0) as u32, (area.3 - area.1) as u32);
        let mut buf = vec![0u8; w as usize * h as usize * 4];
        let mut b = Builder::new();
        b.push_transform(Transform::translate(-area.0 as f32, -area.1 as f32));
        items(&mut b);
        let list = b.finish();
        self.kit.renderer.render(&list, &mut buf, w, h, w as usize * 4, &[]);
        buf
    }

    /// Cobertura (0..255) del recorte en la caja, o `None` si no hay recorte.
    fn clip_mask(&self, clip: &Option<Arc<Vec<(w::CanvasPath, bool)>>>, area: Area) -> Option<Vec<u8>> {
        let list = clip.as_ref()?;
        let n = ((area.2 - area.0) * (area.3 - area.1)) as usize;
        let mut mask = vec![255u8; n];
        for (p, eo) in list.iter() {
            let layer = self.render_layer(area, |b| {
                b.fill_path(gfx_path(p), if *eo { FillRule::EvenOdd } else { FillRule::NonZero }, Color::WHITE);
            });
            for (m, px) in mask.iter_mut().zip(layer.as_chunks::<4>().0) {
                *m = ((*m as u32 * px[3] as u32 + 127) / 255) as u8;
            }
        }
        Some(mask)
    }

    fn clip_bounds(&self, clip: &Option<Arc<Vec<(w::CanvasPath, bool)>>>) -> Option<Area> {
        let full = (0, 0, self.width as i32, self.height as i32);
        let Some(list) = clip else { return Some(full) };
        let mut a = full;
        for (p, _) in list.iter() {
            a = intersect(a, area_of(gfx_path(p).bounds().inflate(1.0, 1.0), self.width, self.height)?)?;
        }
        Some(a)
    }

    /// Como el final de `paint`, sin una capa del tamano de la caja: se pinta y compone solo lo
    /// que la forma puede tocar, asi que un trazo largo cuesta segun lo que mide y no segun su
    /// caja. No vale con filtros ni con los operadores que borran fuera.
    fn paint_tiles(&mut self, st: &w::DrawState, area: Area, items: &dyn Fn(&mut Builder)) {
        let mut b = Builder::new();
        b.push_transform(Transform::translate(-area.0 as f32, -area.1 as f32));
        items(&mut b);
        let list = b.finish();
        let mask = self.clip_mask(&st.clip, area);
        let (width, height) = ((area.2 - area.0) as u32, (area.3 - area.1) as u32);
        let kit = self.kit.clone();
        // Sin recorte, alfa global ni otra composicion, un relleno de un color se mezcla sobre
        // el propio lienzo: da lo mismo que hacerlo en una capa y componerla.
        let plain = mask.is_none() && st.alpha >= 1.0 && st.op == w::CompositeOp::SourceOver;
        let stride = self.width as usize * 4;
        let mut row = Vec::new();
        kit.renderer.render_tiles(&list, width, height, &mut |piece| match piece {
            Piece::Tile(tile, pixels) => {
                let part = (area.0 + tile.x, area.1 + tile.y, area.0 + tile.right(), area.1 + tile.bottom());
                let skip = tile.y as usize * width as usize + tile.x as usize;
                let mask = mask.as_deref().and_then(|m| m.get(skip..)).map(|data| Rows { data, stride: width as usize });
                self.composite_from(Rows { data: pixels, stride: tile.w as usize * 4 }, part, mask, st.alpha, st.op);
            }
            Piece::Solid { x, y, color, cover } => {
                let (x, y) = (area.0 + x, area.1 + y);
                if plain {
                    let start = y as usize * stride + x as usize * 4;
                    if let Some(to) = self.pixels().and_then(|px| px.get_mut(start..start + cover.len() * 4)) {
                        blend_solid_mask(to, color, cover);
                    }
                    return;
                }
                row.clear();
                row.resize(cover.len() * 4, 0);
                blend_solid_mask(&mut row, color, cover);
                let skip = (y - area.1) as usize * width as usize + (x - area.0) as usize;
                let mask = mask.as_deref().and_then(|m| m.get(skip..)).map(|data| Rows { data, stride: width as usize });
                let part = (x, y, x + cover.len() as i32, y + 1);
                self.composite_from(Rows { data: &row, stride: row.len() }, part, mask, st.alpha, st.op);
            }
        });
    }

    /// Dibuja `items` (en coordenadas del lienzo) con todo el estado. `bounds` es lo que
    /// pueden tocar, en pixeles del lienzo; con `tiled` se pinta por baldosas cuando se puede.
    fn paint(&mut self, st: &w::DrawState, bounds: Rect, tiled: bool, items: &dyn Fn(&mut Builder)) {
        if self.image.is_none() || st.alpha <= 0.0 {
            return;
        }
        let Some(clip_area) = self.clip_bounds(&st.clip) else { return };
        let unbounded = unbounded(st.op);
        // Lo que alcanzan el desenfoque de los filtros.
        let mut reach = 0.0f32;
        for f in &st.filters {
            match f {
                w::CanvasFilter::Blur(s) => reach += 3.0 * s.min(MAX_SIGMA),
                w::CanvasFilter::DropShadow { dx, dy, blur, .. } => reach += dx.abs().max(dy.abs()) + 3.0 * blur.min(MAX_SIGMA),
                _ => {}
            }
        }
        let shape = bounds.inflate(reach + 1.0, reach + 1.0);
        // Lo que ocupa la capa antes de su ultimo paso: con un solo filtro, la forma y, si es
        // `drop-shadow`, lo que se extiende su sombra antes de desplazarse.
        let drawn = match st.filters[..] {
            [] => bounds.inflate(1.0, 1.0),
            [w::CanvasFilter::DropShadow { blur, .. }] => bounds.inflate(3.0 * blur.min(MAX_SIGMA) + 1.0, 3.0 * blur.min(MAX_SIGMA) + 1.0),
            [_] => bounds.inflate(1.0, 1.0),
            _ => shape,
        };
        let area = if unbounded { Some(clip_area) } else { area_of(shape, self.width, self.height).and_then(|a| intersect(a, clip_area)) };
        // La sombra se dibuja aunque la forma caiga fuera del lienzo.
        if let Some(sh) = st.shadow {
            let sigma = (sh.blur / 2.0).min(MAX_SIGMA);
            let sb = shape.translate(sh.dx, sh.dy).inflate(3.0 * sigma + 1.0, 3.0 * sigma + 1.0);
            if let Some(sa) = area_of(sb, self.width, self.height).and_then(|a| intersect(a, clip_area)) {
                // La capa de la forma, en la caja de la sombra desplazada y lo que el desenfoque
                // toma de alrededor, tambien fuera del lienzo.
                let m = (3.0 * sigma).ceil() as i32;
                let content = if st.filters.is_empty() { drawn } else { shape };
                let wide = with_margin(sa, m, content.translate(sh.dx, sh.dy));
                // Con tope: la caja no puede desbordar.
                let (dx, dy) = (sh.dx.round().clamp(-1e9, 1e9) as i32, sh.dy.round().clamp(-1e9, 1e9) as i32);
                let src = (wide.0 - dx, wide.1 - dy, wide.2 - dx, wide.3 - dy);
                let mut layer = self.render_layer(src, items);
                self.filter(&mut layer, src, &st.filters);
                shadow::cast(&mut layer, (wide.2 - wide.0) as usize, (wide.3 - wide.1) as usize, color(sh.color), sigma);
                if sigma > 0.0 {
                    layer = crop(&layer, wide, sa);
                }
                let mask = self.clip_mask(&st.clip, sa);
                self.composite(&layer, sa, mask.as_deref(), st.alpha, st.op);
            }
        }
        let Some(area) = area else { return };
        if tiled && !unbounded && st.filters.is_empty() && !self.old_way() {
            return self.paint_tiles(st, area, items);
        }
        // El desenfoque y la sombra toman tambien de lo que cae fuera del lienzo: la capa se
        // dibuja y filtra con ese margen y despues se queda la parte de dentro.
        let m = reach.ceil().clamp(0.0, FILTER_MARGIN) as i32;
        let wide = with_margin(area, m, drawn);
        let mut layer = self.render_layer(wide, items);
        self.filter(&mut layer, wide, &st.filters);
        if m > 0 {
            layer = crop(&layer, wide, area);
        }
        let mask = self.clip_mask(&st.clip, area);
        self.composite(&layer, area, mask.as_deref(), st.alpha, st.op);
    }

    /// El relleno de un color de un rectangulo de lados rectos, sin sombra, filtros ni un
    /// operador que borre fuera. Sus filas solo son de tres clases (la de arriba, las de en medio
    /// y la de abajo): se rasteriza una de cada y se mezcla fila a fila.
    fn paint_rect(&mut self, st: &w::DrawState, rect: [f32; 4], colour: [u8; 4]) {
        let [x0, y0, x1, y1] = rect;
        if self.image.is_none() || st.alpha <= 0.0 {
            return;
        }
        let Some(clip_area) = self.clip_bounds(&st.clip) else { return };
        // La misma caja que `paint`, para que la cobertura del recorte sea la misma.
        let shape = Rect::new(x0, y0, x1 - x0, y1 - y0).inflate(2.0, 2.0);
        let Some(area) = area_of(shape, self.width, self.height).and_then(|a| intersect(a, clip_area)) else { return };
        let covered = (x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32);
        let Some(part) = intersect(area, covered) else { return };
        let mask = self.clip_mask(&st.clip, area);
        let premul = color(colour).premul();
        let (stride, width) = (self.width as usize * 4, (part.2 - part.0) as usize);
        // La cobertura de la fila `y`, la que daria el rasterizador con todo el rectangulo, y si es
        // toda completa. Sobre pixeles enteros no hay nada que rasterizar.
        let whole = whole_pixels(rect).is_some();
        let mut raster = Rasterizer::new(1, 1);
        let mut line = |y: i32| {
            if whole {
                return (Vec::new(), true);
            }
            let (top, bottom, origin) = (y0 - y as f32, y1 - y as f32, part.0 as f32);
            raster.reset(width, 1);
            raster.line(x0 - origin, top, x0 - origin, bottom);
            raster.line(x1 - origin, bottom, x1 - origin, top);
            let mut out = vec![0u8; width];
            raster.accumulate(FillRule::NonZero, &mut out, width);
            let solid = out.iter().all(|&c| c == 255);
            (out, solid)
        };
        let first = line(part.1);
        let last = line(part.3 - 1);
        let middle = (part.3 - part.1 > 2).then(|| line(part.1 + 1));
        let plain = mask.is_none() && st.alpha >= 1.0 && st.op == w::CompositeOp::SourceOver;
        let lw = (area.2 - area.0) as usize;
        let mut source = Vec::new();
        for y in part.1..part.3 {
            let (cover, solid) = match &middle {
                _ if y == part.1 => &first,
                Some(middle) if y < part.3 - 1 => middle,
                _ => &last,
            };
            let blend = |row: &mut [u8]| if *solid { blend_solid(row, premul) } else { blend_solid_mask(row, premul, cover) };
            if plain {
                let start = y as usize * stride + part.0 as usize * 4;
                let Some(row) = self.pixels().and_then(|px| px.get_mut(start..start + width * 4)) else { return };
                blend(row);
                continue;
            }
            source.clear();
            source.resize(width * 4, 0);
            blend(&mut source);
            let skip = (y - area.1) as usize * lw + (part.0 - area.0) as usize;
            let mask = mask.as_deref().and_then(|m| m.get(skip..)).map(|data| Rows { data, stride: lw });
            self.composite_from(Rows { data: &source, stride: 0 }, (part.0, y, part.2, y + 1), mask, st.alpha, st.op);
        }
    }

    fn filter(&self, layer: &mut [u8], area: Area, filters: &[w::CanvasFilter]) {
        let (w, h) = ((area.2 - area.0) as usize, (area.3 - area.1) as usize);
        for f in filters {
            match *f {
                w::CanvasFilter::Blur(s) => blur(layer, w, h, 4, s.min(MAX_SIGMA)),
                w::CanvasFilter::Brightness(v) => apply_color_filter(layer, &Filter::Brightness(v)),
                w::CanvasFilter::Contrast(v) => apply_color_filter(layer, &Filter::Contrast(v)),
                w::CanvasFilter::Grayscale(v) => apply_color_filter(layer, &Filter::Grayscale(v)),
                w::CanvasFilter::HueRotate(v) => apply_color_filter(layer, &Filter::HueRotate(v)),
                w::CanvasFilter::Invert(v) => apply_color_filter(layer, &Filter::Invert(v)),
                w::CanvasFilter::Opacity(v) => apply_color_filter(layer, &Filter::Opacity(v)),
                w::CanvasFilter::Saturate(v) => apply_color_filter(layer, &Filter::Saturate(v)),
                w::CanvasFilter::Sepia(v) => apply_color_filter(layer, &Filter::Sepia(v)),
                w::CanvasFilter::DropShadow { dx, dy, blur: b, color: c } => {
                    let mut shadow = layer.to_vec();
                    let c = color(c);
                    for px in shadow.as_chunks_mut::<4>().0 {
                        let a = px[3] as u32 * c.a as u32 / 255;
                        let m = |v: u8| (v as u32 * a / 255) as u8;
                        *px = [m(c.b), m(c.g), m(c.r), a as u8];
                    }
                    if b > 0.0 {
                        blur(&mut shadow, w, h, 4, b.min(MAX_SIGMA));
                    }
                    let (ox, oy) = (dx.round() as i64, dy.round() as i64);
                    let src = layer.to_vec();
                    for y in 0..h as i64 {
                        for x in 0..w as i64 {
                            let (sx, sy) = (x.saturating_sub(ox), y.saturating_sub(oy));
                            let s = if sx >= 0 && sy >= 0 && sx < w as i64 && sy < h as i64 {
                                let i = (sy as usize * w + sx as usize) * 4;
                                [shadow[i], shadow[i + 1], shadow[i + 2], shadow[i + 3]]
                            } else {
                                [0; 4]
                            };
                            let i = (y as usize * w + x as usize) * 4;
                            let top = &src[i..i + 4];
                            let ia = 255 - top[3] as u32;
                            for k in 0..4 {
                                layer[i + k] = (top[k] as u32 + s[k] as u32 * ia / 255).min(255) as u8;
                            }
                        }
                    }
                }
            }
        }
    }

    /// Compone una capa (BGRA premultiplicado) del tamano de `area` sobre el lienzo.
    fn composite(&mut self, layer: &[u8], area: Area, mask: Option<&[u8]>, alpha: f32, op: w::CompositeOp) {
        let lw = (area.2 - area.0) as usize;
        self.composite_from(Rows { data: layer, stride: lw * 4 }, area, mask.map(|data| Rows { data, stride: lw }), alpha, op);
    }

    /// Compone `src` sobre la caja `area` del lienzo, con la cobertura `mask` del recorte.
    fn composite_from(&mut self, src: Rows<'_>, area: Area, mask: Option<Rows<'_>>, alpha: f32, op: w::CompositeOp) {
        #[cfg(test)]
        let old_way = self.old_way;
        let stride = self.width as usize * 4;
        let start = area.1 as usize * stride + area.0 as usize * 4;
        let Some(dst) = self.pixels().and_then(|px| px.get_mut(start..)) else { return };
        let (width, height) = ((area.2 - area.0) as usize, (area.3 - area.1) as usize);
        let (mix, alpha) = (Mix { dst, dst_stride: stride, src, mask, width, height }, alpha.clamp(0.0, 1.0));
        #[cfg(test)]
        if old_way {
            return mix::tests::old_composite(mix, alpha, op);
        }
        mix::composite(mix, alpha, op);
    }

    /// `drawImage` sin escalar ni girar y en pixeles enteros, sin sombra ni filtros: la capa
    /// seria la imagen tal cual, asi que se compone directamente desde ella. Los operadores que
    /// borran fuera de la forma no pasan por aqui; los demas no tocan nada donde la capa es
    /// transparente.
    fn paint_copy(&mut self, st: &w::DrawState, bounds: Rect, image: &Image, copy: Copy1To1) {
        if self.image.is_none() || st.alpha <= 0.0 {
            return;
        }
        let Some(clip_area) = self.clip_bounds(&st.clip) else { return };
        // La misma caja que `paint`, para que la cobertura del recorte sea la misma.
        let shape = bounds.inflate(1.0, 1.0);
        let Some(area) = area_of(shape, self.width, self.height).and_then(|a| intersect(a, clip_area)) else { return };
        let (x, y) = copy.at;
        let Some(part) = intersect(area, (x, y, x + copy.size.0, y + copy.size.1)) else { return };
        let mask = self.clip_mask(&st.clip, area);
        let stride = image.width as usize * 4;
        let first = (copy.from.1 + part.1 - y) as usize * stride + (copy.from.0 + part.0 - x) as usize * 4;
        let Some(data) = image.data.get(first..) else { return };
        let lw = (area.2 - area.0) as usize;
        let skip = (part.1 - area.1) as usize * lw + (part.0 - area.0) as usize;
        let mask = mask.as_deref().and_then(|m| m.get(skip..)).map(|data| Rows { data, stride: lw });
        self.composite_from(Rows { data, stride }, part, mask, st.alpha, st.op);
    }

    /// Anade a `b` el relleno de `path` (espacio de usuario de `t`) con una pintura cualquiera.
    fn fill_items(b: &mut Builder, path: Path, rule: FillRule, paint: &w::CanvasPaint, t: &Transform, area: Rect) {
        match paint {
            w::CanvasPaint::Color(c) => {
                b.push_transform(*t);
                b.fill_path(path, rule, color(*c));
                b.pop_transform();
            }
            w::CanvasPaint::Gradient(g) => {
                if let Some(p) = gradient(g) {
                    b.push_transform(*t);
                    b.fill_path(path, rule, p);
                    b.pop_transform();
                }
            }
            w::CanvasPaint::Pattern(p) => {
                b.push_transform(*t);
                b.push_clip_path(path, rule);
                pattern_tiles(b, p, t, area);
                b.pop_clip();
                b.pop_transform();
            }
        }
    }
}

/// Baldosas de un patron que cubren `area` (pixeles del lienzo), bajo la transformacion `t`.
fn pattern_tiles(b: &mut Builder, p: &w::PatternSpec, t: &Transform, area: Rect) {
    let Some(img) = image_of(&p.image) else { return };
    let pt = matrix(&p.transform);
    let Some(inv) = t.pre(&pt).invert() else { return };
    // Caja del area en el espacio del patron.
    let r = inv.map_rect(&area);
    let (iw, ih) = (img.width as f32, img.height as f32);
    // Copiada pixel a pixel (sin giro ni escala, en pixeles enteros) la union de las baldosas no
    // se nota, y como imagenes es lo mas rapido. Si no, una sola pintura que repite la imagen:
    // baldosa a baldosa quedaban costuras.
    let m = t.pre(&pt);
    if !(m.b == 0.0 && m.c == 0.0 && m.a.abs() == 1.0 && m.d.abs() == 1.0 && m.e.fract() == 0.0 && m.f.fract() == 0.0) {
        let (x, w) = if p.repeat_x { (r.x, r.w) } else { (0.0, iw) };
        let (y, h) = if p.repeat_y { (r.y, r.h) } else { (0.0, ih) };
        b.push_transform(pt);
        b.pattern(&img, Rect::new(x, y, w, h), (p.repeat_x, p.repeat_y), ImageQuality::Low);
        b.pop_transform();
        return;
    }
    let (x0, x1) = if p.repeat_x { ((r.x / iw).floor() as i64, ((r.x + r.w) / iw).ceil() as i64) } else { (0, 1) };
    let (y0, y1) = if p.repeat_y { ((r.y / ih).floor() as i64, ((r.y + r.h) / ih).ceil() as i64) } else { (0, 1) };
    // Con un area enorme los indices se saturan y la resta no cabria.
    let count = (x1.saturating_sub(x0).max(0) as u64).saturating_mul(y1.saturating_sub(y0).max(0) as u64);
    if count == 0 || count > MAX_TILES as u64 {
        return;
    }
    b.push_transform(pt);
    for ty in y0..y1 {
        for tx in x0..x1 {
            let dest = Rect::new(tx as f32 * iw, ty as f32 * ih, iw, ih);
            b.draw_image_part(&img, Rect::new(0.0, 0.0, iw, ih), dest, ImageQuality::Low);
        }
    }
    b.pop_transform();
}

fn device_bounds(path: &Path, t: &Transform, inflate: f32) -> Rect {
    t.map_rect(&path.bounds()).inflate(inflate, inflate)
}

impl w::CanvasBackend for GfxCanvas {
    fn resize(&mut self, width: u32, height: u32) -> bool {
        self.width = width;
        self.height = height;
        self.image = None;
        if width == 0 || height == 0 {
            return true;
        }
        let Some(n) = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4)) else { return false };
        match Image::new(width, height, vec![0; n]) {
            Some(i) => {
                self.image = Some(i);
                true
            }
            None => false,
        }
    }

    fn draw(&mut self, st: &w::DrawState, op: w::DrawOp<'_>) {
        let t = matrix(&st.transform);
        match op {
            w::DrawOp::Fill { path, even_odd, paint } => {
                if let w::CanvasPaint::Color(c) = paint
                    && st.shadow.is_none()
                    && st.filters.is_empty()
                    && !unbounded(st.op)
                    && !self.old_way()
                    && let Some(rect) = axis_rect(path)
                    && exact_transform(&st.transform, rect)
                {
                    return self.paint_rect(st, rect, *c);
                }
                let p = gfx_path(path);
                let bounds = p.bounds().inflate(1.0, 1.0);
                let rule = if even_odd { FillRule::EvenOdd } else { FillRule::NonZero };
                // El trazado ya esta en pixeles del lienzo; la pintura, en el espacio de usuario.
                let Some(user) = to_user(path, &st.transform) else { return };
                let up = gfx_path(&user);
                let paint = paint.clone();
                let tiled = matches!(paint, w::CanvasPaint::Color(_)) || bounds.w * bounds.h < BIG_FILL;
                self.paint(st, bounds, tiled, &|b| GfxCanvas::fill_items(b, up.clone(), rule, &paint, &t, bounds));
                let _ = p;
            }
            w::DrawOp::Stroke { path, style, paint } => {
                let Some(user) = to_user(path, &st.transform) else { return };
                let up = gfx_path(&user);
                let stroke = gfx_stroke(style);
                let e = style.width * style.miter_limit.max(1.0) + 2.0;
                let bounds = device_bounds(&up, &t, 0.0);
                let scale = t.mean_scale().max(1e-6);
                let bounds = bounds.inflate(e * scale, e * scale);
                let paint = paint.clone();
                self.paint(st, bounds, true, &|b| match &paint {
                    w::CanvasPaint::Color(c) => {
                        b.push_transform(t);
                        b.stroke_path(up.clone(), stroke.clone(), color(*c));
                        b.pop_transform();
                    }
                    w::CanvasPaint::Gradient(g) => {
                        if let Some(p) = gradient(g) {
                            b.push_transform(t);
                            b.stroke_path(up.clone(), stroke.clone(), p);
                            b.pop_transform();
                        }
                    }
                    w::CanvasPaint::Pattern(_) => {
                        // El contorno del trazo como trazado, para recortar el patron.
                        let polys = up.flatten(&Transform::IDENTITY, 0.25 / scale);
                        let outline = stroke_polygons(&polys, &stroke, 0.25 / scale);
                        let mut op = Path::new();
                        for poly in outline {
                            for (i, (x, y)) in poly.iter().enumerate() {
                                if i == 0 {
                                    op.move_to(*x, *y)
                                } else {
                                    op.line_to(*x, *y)
                                };
                            }
                            op.close();
                        }
                        GfxCanvas::fill_items(b, op, FillRule::NonZero, &paint, &t, bounds);
                    }
                });
            }
            w::DrawOp::Image { image, src, dst } => {
                let Some(img) = image_of(image) else { return };
                let d = Rect::new(dst[0], dst[1], dst[2], dst[3]);
                let bounds = t.map_rect(&d).inflate(1.0, 1.0);
                let q = if !st.smoothing {
                    ImageQuality::Pixelated
                } else if st.quality == 0 {
                    ImageQuality::Low
                } else {
                    ImageQuality::High
                };
                let s = Rect::new(src[0], src[1], src[2], src[3]);
                if !self.old_way()
                    && st.shadow.is_none()
                    && st.filters.is_empty()
                    && !unbounded(st.op)
                    && let Some(copy) = copy_1_to_1(&t, src, dst, &img)
                {
                    return self.paint_copy(st, bounds, &img, copy);
                }
                self.paint(st, bounds, bounds.w * bounds.h < BIG_FILL, &|b| {
                    b.push_transform(t);
                    b.draw_image_part(&img, s, d, q);
                    b.pop_transform();
                });
            }
            w::DrawOp::Text { text, font, x, y, max_width, anchor, baseline, rtl, paint, stroke } => {
                let fonts = self.kit.current_fonts();
                // En las pruebas, sin nada guardado y con la caja de los contornos, para comparar.
                let laid = if self.old_way() { Arc::new(lay_out(&fonts.shaper, text, font, rtl)) } else { fonts.line(text, font, rtl) };
                if laid.runs.is_empty() {
                    return;
                }
                let sx = match max_width {
                    Some(m) if laid.width > m && laid.width > 0.0 => m / laid.width,
                    _ => 1.0,
                };
                let dx = match anchor {
                    w::TextAnchor::Left => 0.0,
                    w::TextAnchor::Center => -laid.width * sx / 2.0,
                    w::TextAnchor::Right => -laid.width * sx,
                };
                let dy = baseline_shift(baseline, &laid, font.size);
                let tt = t.pre(&Transform::translate(x + dx, y + dy)).pre(&Transform::scale(sx, 1.0));
                // Como texto, sin contornos: solo para trazar o para otra pintura que un color.
                let as_text = stroke.is_none() && matches!(paint, w::CanvasPaint::Color(_));
                let outline = if as_text { Path::new() } else { text_outline(&laid, stroke.is_none()) };
                let mut glyphs = tt.map_rect(&fonts.bounds(&laid, stroke.is_none()));
                // Los glifos en PNG no tienen contorno: se pintan como son, sea cual sea la pintura.
                let pictures = laid.runs.iter().any(|(run, _)| run.font.has_bitmap_glyphs());
                if let (true, w::CanvasPaint::Color(c)) = (as_text, paint) {
                    glyphs = self.with_colour_glyphs(glyphs, &laid, &tt, color(*c));
                } else if pictures {
                    glyphs = self.with_colour_glyphs(glyphs, &laid, &tt, Color::BLACK);
                }
                #[cfg(test)]
                if self.old_way {
                    glyphs = tt.map_rect(&text_outline(&laid, stroke.is_none()).bounds());
                }
                #[cfg(test)]
                if self.whole_text_box {
                    glyphs = Rect::new(0.0, 0.0, self.width as f32, self.height as f32);
                }
                let sw = stroke.map_or(0.0, |s| s.width * s.miter_limit.max(1.0));
                let e = 2.0 + sw * tt.mean_scale();
                let bounds = glyphs.inflate(e, e);
                let paint = paint.clone();
                let stroke = stroke.cloned();
                self.paint(st, bounds, true, &|b| {
                    match (&stroke, &paint) {
                        (None, w::CanvasPaint::Color(c)) => {
                            b.push_transform(tt);
                            for (run, x0) in &laid.runs {
                                b.shaped_run(run, Point::new(*x0, 0.0), color(*c));
                            }
                            b.pop_transform();
                        }
                        (None, _) => GfxCanvas::fill_items(b, outline.clone(), FillRule::NonZero, &paint, &tt, bounds),
                        (Some(s), w::CanvasPaint::Color(c)) => {
                            b.push_transform(tt);
                            b.stroke_path(outline.clone(), gfx_stroke(s), color(*c));
                            b.pop_transform();
                        }
                        (Some(s), w::CanvasPaint::Gradient(g)) => {
                            if let Some(p) = gradient(g) {
                                b.push_transform(tt);
                                b.stroke_path(outline.clone(), gfx_stroke(s), p);
                                b.pop_transform();
                            }
                        }
                        (Some(_), w::CanvasPaint::Pattern(_)) => GfxCanvas::fill_items(b, outline.clone(), FillRule::NonZero, &paint, &tt, bounds),
                    }
                    if pictures && !(stroke.is_none() && matches!(paint, w::CanvasPaint::Color(_))) {
                        let ink = match paint {
                            w::CanvasPaint::Color(c) => color(c),
                            _ => Color::BLACK,
                        };
                        b.push_transform(tt);
                        for (run, x0) in &laid.runs {
                            draw_pictures(b, run, *x0, ink);
                        }
                        b.pop_transform();
                    }
                });
            }
            w::DrawOp::Clear { path } => {
                // Sobre pixeles enteros y sin recorte, filas a cero.
                if st.clip.is_none()
                    && !self.old_way()
                    && let Some(rect) = axis_rect(path).and_then(whole_pixels)
                {
                    let Some(part) = intersect(rect, (0, 0, self.width as i32, self.height as i32)) else { return };
                    let stride = self.width as usize * 4;
                    let Some(pixels) = self.pixels() else { return };
                    for y in part.1..part.3 {
                        if let Some(row) = pixels.get_mut(y as usize * stride + part.0 as usize * 4..y as usize * stride + part.2 as usize * 4) {
                            row.fill(0);
                        }
                    }
                    return;
                }
                let p = gfx_path(path);
                let Some(clip_area) = self.clip_bounds(&st.clip) else { return };
                let Some(area) = area_of(p.bounds().inflate(1.0, 1.0), self.width, self.height).and_then(|a| intersect(a, clip_area)) else { return };
                let layer = self.render_layer(area, |b| {
                    b.fill_path(p.clone(), FillRule::NonZero, Color::WHITE);
                });
                let mask = self.clip_mask(&st.clip, area);
                let width = self.width as usize;
                let lw = (area.2 - area.0) as usize;
                let Some(px) = self.pixels() else { return };
                for y in area.1..area.3 {
                    for x in area.0..area.2 {
                        let li = (y - area.1) as usize * lw + (x - area.0) as usize;
                        let mut c = layer[li * 4 + 3] as u32;
                        if let Some(m) = &mask {
                            c = c * m[li] as u32 / 255;
                        }
                        if c == 0 {
                            continue;
                        }
                        let di = (y as usize * width + x as usize) * 4;
                        for k in 0..4 {
                            px[di + k] = (px[di + k] as u32 * (255 - c) / 255) as u8;
                        }
                    }
                }
            }
        }
    }

    fn read(&self, x: i32, y: i32, w: u32, h: u32) -> Vec<u8> {
        match &self.image {
            Some(img) => w::Bitmap { width: img.width, height: img.height, data: img.data.clone() }.read_rgba(x, y, w, h),
            None => vec![0; w as usize * h as usize * 4],
        }
    }

    fn write(&mut self, x: i32, y: i32, w: u32, h: u32, rgba: &[u8]) {
        let (cw, ch) = (self.width as i64, self.height as i64);
        let Some(px) = self.pixels() else { return };
        // Las columnas del rectangulo que caen dentro.
        let first = (-i64::from(x)).clamp(0, i64::from(w));
        let end = (cw - i64::from(x)).clamp(first, i64::from(w));
        for row in 0..i64::from(h) {
            let ty = i64::from(y) + row;
            if ty < 0 || ty >= ch || first == end {
                continue;
            }
            let s = ((row * i64::from(w) + first) * 4) as usize;
            let Some(from) = rgba.get(s..).filter(|r| r.len() >= 4) else { return };
            let d = ((ty * cw + i64::from(x) + first) * 4) as usize;
            premultiply(&from[..from.len().min((end - first) as usize * 4)], &mut px[d..]);
        }
    }

    fn snapshot(&self) -> Option<w::Bitmap> {
        let img = self.image.as_ref()?;
        Some(w::Bitmap { width: img.width, height: img.height, data: img.data.clone() })
    }

    fn measure_text(&mut self, text: &str, font: &w::FontSpec) -> w::TextMeasure {
        let fonts = self.kit.current_fonts();
        let laid = fonts.line(text, font, false);
        let mut m = w::TextMeasure {
            width: laid.width,
            font_ascent: laid.ascent,
            font_descent: laid.descent,
            em_ascent: laid.em_ascent,
            em_descent: font.size - laid.em_ascent,
            hanging: laid.ascent * 0.8,
            alphabetic: 0.0,
            ideographic: -laid.descent,
            ..w::TextMeasure::default()
        };
        // Caja real de los glifos.
        let (mut l, mut r, mut top, mut bottom) = (f32::MAX, f32::MIN, f32::MIN, f32::MAX);
        fonts.with_boxes(|boxes| {
            for (run, x0) in &laid.runs {
                let scale = run.size / run.font.units_per_em().max(1) as f32;
                let mut x = *x0;
                for g in &run.glyphs {
                    if let Some([x_min, y_min, x_max, y_max]) = boxes.get(&run.font, g.id, false) {
                        l = l.min(x + g.x_offset + x_min * scale);
                        r = r.max(x + g.x_offset + x_max * scale);
                        // `y_offset` va hacia abajo; la caja de la fuente, hacia arriba.
                        top = top.max(y_max * scale - g.y_offset);
                        bottom = bottom.min(y_min * scale - g.y_offset);
                    }
                    x += g.x_advance;
                }
            }
        });
        if l <= r {
            m.actual_left = -l;
            m.actual_right = r;
            m.actual_ascent = top;
            m.actual_descent = -bottom;
        }
        m
    }

    fn encode(&self, rgba: &[u8], width: u32, height: u32, mime: &str, quality: Option<f64>) -> Option<(String, Vec<u8>)> {
        encode(rgba, width, height, mime, quality)
    }

    fn hit(&mut self, path: &w::CanvasPath, even_odd: bool, stroke: Option<(&w::StrokeStyle, &w::Matrix)>, x: f32, y: f32) -> bool {
        let Some((s, m)) = stroke else { return false };
        let _ = even_odd;
        let Some(user) = to_user(path, m) else { return false };
        let t = matrix(m);
        let p = gfx_path(&user);
        // Se aplana a la escala del lienzo (centesimas de pixel), en el espacio de usuario.
        let scale = t.mean_scale().clamp(1e-3, 1e3);
        let mut polys = p.flatten(&Transform::scale(scale, scale), 0.01);
        for (points, _) in &mut polys {
            points.iter_mut().for_each(|p| *p = (p.0 / scale, p.1 / scale));
        }
        let outline = stroke_polygons(&polys, &gfx_stroke(s), 0.01 / scale);
        // El borde cuenta como dentro, con lo que el poligono puede apartarse de la curva.
        let edge = 0.012 / scale;
        let Some(inv) = t.invert() else { return false };
        let (px, py) = inv.apply_xy(x, y);
        let mut winding = 0i32;
        for poly in &outline {
            let n = poly.len();
            for k in 0..n {
                let (a, b) = (poly[k], poly[(k + 1) % n]);
                if segment_distance((px, py), a, b) <= edge {
                    return true;
                }
                let cross = (b.0 - a.0) * (py - a.1) - (b.1 - a.1) * (px - a.0);
                if a.1 <= py {
                    if b.1 > py && cross > 0.0 {
                        winding += 1;
                    }
                } else if b.1 <= py && cross < 0.0 {
                    winding -= 1;
                }
            }
        }
        winding != 0
    }
}

fn segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx * dx + dy * dy;
    let t = if len > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len).clamp(0.0, 1.0) } else { 0.0 };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// El archivo de unos pixeles RGBA sin premultiplicar: (tipo, bytes).
fn encode(rgba: &[u8], width: u32, height: u32, mime: &str, quality: Option<f64>) -> Option<(String, Vec<u8>)> {
    if mime.eq_ignore_ascii_case("image/jpeg") {
        // Calidad fuera de 0..=1 o sin dar: la de Chrome.
        let q = quality.filter(|q| (0.0..=1.0).contains(q)).unwrap_or(sillar_image::DEFAULT_JPEG_QUALITY);
        let jpeg = sillar_image::encode_jpeg(width, height, rgba, sillar_image::PixelFormat::Straight, q).ok()?;
        return Some(("image/jpeg".into(), jpeg));
    }
    // Cualquier otro tipo cae en PNG, como pide el estandar.
    let png = sillar_image::encode_png(width, height, rgba, sillar_image::PixelFormat::Straight).ok()?;
    Some(("image/png".into(), png))
}

/// Hace un trabajo de `Host::offload`, en el hilo que sea.
#[doc(hidden)] // interno de sillar-engine
pub fn run(work: w::CanvasWork) -> w::CanvasDone {
    match work {
        w::CanvasWork::Decode(bytes) => w::CanvasDone::Decoded(decode(&bytes)),
        w::CanvasWork::Encode { rgba, width, height, mime, quality } => w::CanvasDone::Encoded(encode(&rgba, width, height, &mime, quality)),
        w::CanvasWork::Run { job, .. } => w::CanvasDone::Ran((job.0)()),
    }
}

/// RGBA8 sin premultiplicar a BGRA8 premultiplicado: `(c * a + 127) / 255`. Escribe los pixeles
/// enteros de `from`; `to` no puede ser mas corto.
fn premultiply(from: &[u8], to: &mut [u8]) {
    // Por bloques: casi siempre son opacos, y entonces solo cambian de sitio rojo y azul.
    for (from, to) in from.chunks(64).zip(to.chunks_mut(64)) {
        let pixels = from.as_chunks::<4>().0.iter().zip(to.as_chunks_mut::<4>().0);
        if from.as_chunks::<4>().0.iter().all(|p| p[3] == 255) {
            for (p, q) in pixels {
                *q = [p[2], p[1], p[0], 255];
            }
        } else {
            for (p, q) in pixels {
                let a = u32::from(p[3]);
                let m = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
                *q = [m(p[2]), m(p[1]), m(p[0]), p[3]];
            }
        }
    }
}

/// Decodifica una imagen a `Bitmap` (`createImageBitmap(blob)`).
#[doc(hidden)] // interno de sillar-engine
pub fn decode(bytes: &[u8]) -> Option<w::Bitmap> {
    let limits = sillar_image::Limits { max_pixels: 1 << 26, max_bytes: 1 << 28, ..sillar_image::Limits::default() };
    let mut img = sillar_image::decode(bytes, &limits).ok()?;
    for p in img.rgba.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    w::Bitmap::new(img.width, img.height, img.rgba.into())
}

mod shadow;
#[cfg(test)]
mod tests;
mod textcache;
