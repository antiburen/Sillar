//! Lo que se guarda del texto de un lienzo: las lineas ya compuestas y la caja de cada glifo. Un
//! juego o una grafica escribe lo mismo en cada fotograma, y componerlo de nuevo, o sacar los
//! contornos solo para medirlos, costaba mas que pintarlo. Lo comparten los lienzos de una
//! pagina, tiene tope y se tira al cambiar las fuentes.

use super::{Laid, lay_out};
use sillar_gfx::Rect;
use sillar_text::TextShaper;
use sillar_text::font::{BBoxSink, Font, OutlineSink};
use sillar_webapi_host::canvas_api as w;
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, Mutex, PoisonError};

/// Lineas guardadas como mucho.
pub(super) const MAX_LINES: usize = 512;
/// Un texto mas largo que esto (o con una lista de familias mas larga) no se guarda.
const MAX_LINE_BYTES: usize = 256;
/// Glifos guardados entre todas las lineas.
pub(super) const MAX_GLYPHS: usize = 16_384;
/// Cajas de glifo guardadas.
const MAX_BOXES: usize = 4096;

struct Line {
    text: String,
    font: w::FontSpec,
    rtl: bool,
    laid: Arc<Laid>,
}

/// Caja del contorno de un glifo en unidades de la fuente, con `y` hacia arriba: x0, y0, x1, y1.
type GlyphBox = Option<[f32; 4]>;

#[derive(Default)]
struct Cache {
    lines: HashMap<u64, Line>,
    glyphs: usize,
    boxes: Boxes,
}

/// Las cajas de glifo guardadas, por fuente, glifo e inclinacion simulada.
#[derive(Default)]
pub(super) struct Boxes(HashMap<(u64, u16, bool), GlyphBox>);

impl Boxes {
    /// La caja del contorno de `gid`, el de la inclinada simulada si `slanted`.
    pub(super) fn get(&mut self, font: &Font, gid: u16, slanted: bool) -> GlyphBox {
        let key = (font.key(), gid, slanted);
        if let Some(found) = self.0.get(&key) {
            return *found;
        }
        let measured = measure(font, gid, if slanted { sillar_text::SYNTHETIC_SLANT } else { 0.0 });
        if self.0.len() >= MAX_BOXES {
            self.0.clear();
        }
        self.0.insert(key, measured);
        measured
    }
}

/// El compositor de texto con lo guardado de el.
pub(super) struct Fonts {
    pub(super) shaper: TextShaper,
    hasher: RandomState,
    cache: Mutex<Cache>,
}

/// Los puntos de un contorno inclinado como los pinta la pagina.
struct Slanted(BBoxSink, f32);

impl OutlineSink for Slanted {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x + self.1 * y, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x + self.1 * y, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1 + self.1 * y1, y1, x + self.1 * y, y);
    }
    fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1 + self.1 * y1, y1, x2 + self.1 * y2, y2, x + self.1 * y, y);
    }
    fn close(&mut self) {}
}

fn measure(font: &Font, gid: u16, slant: f32) -> GlyphBox {
    let mut sink = Slanted(BBoxSink::default(), slant);
    font.outline(gid, &mut sink);
    sink.0.bbox.map(|b| [b.x_min, b.y_min, b.x_max, b.y_max])
}

impl Fonts {
    pub(super) fn new(shaper: TextShaper) -> Fonts {
        Fonts { shaper, hasher: RandomState::new(), cache: Mutex::default() }
    }

    /// Lineas y glifos guardados.
    #[cfg(test)]
    pub(super) fn kept(&self) -> (usize, usize) {
        let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        (cache.lines.len(), cache.glyphs)
    }

    /// `text` compuesto con `font`, de lo guardado si ya se hizo.
    pub(super) fn line(&self, text: &str, font: &w::FontSpec, rtl: bool) -> Arc<Laid> {
        let families: usize = font.families.iter().map(String::len).sum();
        if text.len() > MAX_LINE_BYTES || families > MAX_LINE_BYTES {
            return Arc::new(lay_out(&self.shaper, text, font, rtl));
        }
        let key = self.hasher.hash_one((text, rtl, font.size.to_bits(), font.weight.to_bits(), font.italic, &font.families));
        {
            let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(line) = cache.lines.get(&key)
                && line.text == text
                && line.rtl == rtl
                && line.font == *font
            {
                return line.laid.clone();
            }
        }
        // Se compone fuera del candado.
        let laid = Arc::new(lay_out(&self.shaper, text, font, rtl));
        let glyphs: usize = laid.runs.iter().map(|(r, _)| r.glyphs.len()).sum();
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if cache.lines.len() >= MAX_LINES || cache.glyphs + glyphs > MAX_GLYPHS {
            cache.lines.clear();
            cache.glyphs = 0;
        }
        cache.glyphs += glyphs;
        cache.lines.insert(key, Line { text: text.to_string(), font: font.clone(), rtl, laid: laid.clone() });
        laid
    }

    /// Hace algo con las cajas de glifo guardadas.
    pub(super) fn with_boxes<R>(&self, f: impl FnOnce(&mut Boxes) -> R) -> R {
        f(&mut self.cache.lock().unwrap_or_else(PoisonError::into_inner).boxes)
    }

    /// La caja de lo que `laid` pinta, con el origen en la linea base e `y` hacia abajo: la misma
    /// que la de los puntos de sus contornos (`text_outline` con `embolden`), sin sacarlos.
    pub(super) fn bounds(&self, laid: &Laid, embolden: bool) -> Rect {
        self.with_boxes(|boxes| union(boxes, laid, embolden))
    }
}

fn union(boxes: &mut Boxes, laid: &Laid, embolden: bool) -> Rect {
    let mut all: Option<[f32; 4]> = None;
    for (run, x0) in &laid.runs {
        let scale = run.size / run.font.units_per_em().max(1) as f32;
        let skew = run.synthesis.italic;
        let thick = sillar_text::synthetic_bold_offsets(embolden && run.synthesis.bold, run.size).last().unwrap_or(0.0);
        let mut x = *x0;
        for g in &run.glyphs {
            if let Some([x_min, y_min, x_max, y_max]) = boxes.get(&run.font, g.id, skew) {
                let at = x + g.x_offset;
                let (left, right) = (at + x_min * scale, at + thick + x_max * scale);
                let (top, bottom) = (g.y_offset - y_max * scale, g.y_offset - y_min * scale);
                let b = all.get_or_insert([left, top, right, bottom]);
                *b = [b[0].min(left), b[1].min(top), b[2].max(right), b[3].max(bottom)];
            }
            x += g.x_advance;
        }
    }
    all.map_or_else(Rect::default, |[l, t, r, b]| Rect::from_ltrb(l, t, r, b))
}
