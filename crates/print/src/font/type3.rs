//! Fuentes Type 3: cada glifo es un trozo de contenido, en milesimas del em y con `y` hacia arriba.

use super::{Glyph, width};
use crate::Error;
use crate::image::Images;
use crate::object::{Pdf, num, op};
use sillar_gfx::list::FontId;
use sillar_gfx::render::Renderer;
use sillar_gfx::{Color, DisplayList, GlyphInstance, Image, Item};
use sillar_text::Font;
use sillar_text::font::OutlineSink;
use std::fmt::Write as _;
use std::io::Write;
use std::sync::Arc;

/// Pixeles por em de un glifo de color.
const COLOR_EM: f32 = 128.0;

pub(super) enum Kind<'a> {
    /// El contorno relleno.
    Shapes,
    /// Nada: el texto va invisible.
    Blank,
    /// Una imagen del glifo.
    Color(&'a mut Images, &'a Renderer),
}

struct Sink<'a> {
    out: &'a mut String,
    scale: f32,
    last: (f32, f32),
    bbox: [f32; 4],
}

impl Sink<'_> {
    fn point(&mut self, x: f32, y: f32) -> (f32, f32) {
        let (x, y) = (x * self.scale, y * self.scale);
        self.bbox = [self.bbox[0].min(x), self.bbox[1].min(y), self.bbox[2].max(x), self.bbox[3].max(y)];
        (x, y)
    }
}

impl OutlineSink for Sink<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.last = self.point(x, y);
        op(self.out, &[self.last.0, self.last.1], "m");
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.last = self.point(x, y);
        op(self.out, &[self.last.0, self.last.1], "l");
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (from, q, to) = (self.last, self.point(x1, y1), self.point(x, y));
        let toward = |a: (f32, f32)| (a.0 + (q.0 - a.0) * 2.0 / 3.0, a.1 + (q.1 - a.1) * 2.0 / 3.0);
        let (c1, c2) = (toward(from), toward(to));
        op(self.out, &[c1.0, c1.1, c2.0, c2.1, to.0, to.1], "c");
        self.last = to;
    }
    fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, to) = (self.point(x1, y1), self.point(x2, y2), self.point(x, y));
        op(self.out, &[a.0, a.1, b.0, b.1, to.0, to.1], "c");
        self.last = to;
    }
    fn close(&mut self) {
        self.out.push_str("h\n");
    }
}

/// Anade el contorno de un glifo como trazado y devuelve su caja, que incluye el origen.
pub(super) fn outline(font: &Font, gid: u16, out: &mut String) -> [f32; 4] {
    let mut sink = Sink { out, scale: 1000.0 / f32::from(font.units_per_em().max(1)), last: (0.0, 0.0), bbox: [0.0; 4] };
    font.outline(gid, &mut sink);
    sink.bbox
}

fn array(values: &[f32]) -> String {
    let mut out = String::from("[");
    for &v in values {
        num(&mut out, v);
        out.push(' ');
    }
    out.push(']');
    out
}

/// El dibujo de un glifo de color y donde va su caja `[x, y, ancho, alto]`.
fn picture(font: &Font, glyph: Glyph, renderer: &Renderer) -> Option<(Arc<Image>, [f32; 4])> {
    let upem = f32::from(font.units_per_em().max(1));
    let (metrics, margin) = (font.metrics(), upem * 0.1);
    let bounds = font.glyph_bbox(glyph.0);
    let left = bounds.map_or(0.0, |b| b.x_min.min(0.0)) - margin;
    let right = bounds.map_or(0.0, |b| b.x_max).max(font.advance(glyph.0)) + margin;
    let (bottom, top) = (-metrics.descent.abs() - margin, metrics.ascent + margin);
    let pixel = COLOR_EM / upem;
    let side = |v: f32| (v * pixel).ceil().clamp(1.0, COLOR_EM * 8.0) as u32;
    let (w, h) = (side(right - left), side(top - bottom));
    let [r, g, b, a] = glyph.1?;
    let list = DisplayList {
        items: vec![Item::Glyphs {
            font: FontId(0),
            size: COLOR_EM,
            color: Color { r, g, b, a },
            bold: false,
            italic: false,
            glyphs: Arc::new([GlyphInstance { id: glyph.0, x: -left * pixel, y: top * pixel }]),
        }],
        fonts: vec![font.clone()],
        images: Vec::new(),
        background: Color::default(),
    };
    let mut pixels = vec![0u8; w as usize * h as usize * 4];
    renderer.render(&list, &mut pixels, w, h, w as usize * 4, &[]);
    let unit = 1000.0 / COLOR_EM;
    let height = h as f32 * unit;
    Some((Image::new(w, h, pixels)?, [left * 1000.0 / upem, top * 1000.0 / upem - height, w as f32 * unit, height]))
}

/// Escribe en el objeto `id` la fuente con `glyphs`, a los que corresponden los codigos 1, 2...
pub(super) fn write<W: Write>(
    pdf: &mut Pdf<W>,
    id: u32,
    font: &Font,
    glyphs: &[Glyph],
    mut kind: Kind<'_>,
    common: &str,
    stop: &mut dyn FnMut() -> bool,
) -> Result<(), Error> {
    let (mut procs, mut names, mut used) = (String::new(), String::new(), String::new());
    let mut all = [0.0f32, -200.0, 1000.0, 1000.0];
    for (i, &glyph) in glyphs.iter().enumerate() {
        if stop() {
            return Err(Error::Cancelled);
        }
        let code = i + 1;
        let advance = width(font, glyph.0);
        let mut body = String::new();
        match &mut kind {
            Kind::Shapes => {
                let mut path = String::new();
                let b = outline(font, glyph.0, &mut path);
                all = [all[0].min(b[0]), all[1].min(b[1]), all[2].max(b[2]), all[3].max(b[3])];
                op(&mut body, &[advance, 0.0, b[0], b[1], b[2], b[3]], "d1");
                if !path.is_empty() {
                    body.push_str(&path);
                    body.push_str("f\n");
                }
            }
            Kind::Blank => op(&mut body, &[advance, 0.0, 0.0, 0.0, 0.0, 0.0], "d1"),
            Kind::Color(images, renderer) => {
                op(&mut body, &[advance, 0.0], "d0");
                if let Some((image, [x, y, w, h])) = picture(font, glyph, renderer) {
                    let object = images.add(pdf, &image, true)?;
                    body.push_str("q ");
                    op(&mut body, &[w, 0.0, 0.0, h, x, y], "cm");
                    let _ = writeln!(body, "/I{object} Do Q");
                    let _ = write!(used, "/I{object} {object} 0 R ");
                }
            }
        }
        let stream = pdf.id();
        pdf.stream(stream, "", body.as_bytes())?;
        let _ = write!(procs, "/g{code} {stream} 0 R ");
        let _ = write!(names, "/g{code} ");
    }
    pdf.object(
        id,
        &format!(
            "<< /Type /Font /Subtype /Type3 /FontBBox {} /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << {procs}>> \
             /Encoding << /Type /Encoding /Differences [1 {names}] >> /Resources << /XObject << {used}>> >> {common} >>",
            array(&all)
        ),
    )
}
