//! El selector de un `<input type=color>`: un cuadro de saturacion y brillo, el tono, la opacidad
//! si el campo la admite y las muestras de su `<datalist>`. Que hay, donde va y que hacen el
//! teclado y el raton; lo pinta y lo maneja sillar-engine. No hay cuentagotas: leer la pantalla no
//! es cosa de una pagina.
//!
//! El tono, la saturacion y el brillo se cuentan en el espacio de color del campo (sRGB o
//! Display P3) y lo que se escribe es lo que dice HTML para su valor.

use super::draw::{Op, Rgb};
use super::{Act, End, Item, Look, Move, Outcome, Press, Shown, place};
use crate::suggest;
use sillar_css::{AbsColor, Color, ColorSpace};
use sillar_dom::{Document, NodeId};
use sillar_layout::Rect;

const PAD: f32 = 8.0;
const WIDE: f32 = 220.0;
const SQUARE: f32 = 130.0;
const BAR: f32 = 12.0;
const GAP: f32 = 10.0;
const PREVIEW: f32 = 24.0;
const SWATCH: f32 = 18.0;
/// Muestras por fila y las que se ven como mucho.
const PER_ROW: usize = 10;
const MAX_SWATCHES: usize = 4 * PER_ROW;
const CHECKER: f32 = 6.0;

/// Las partes del selector.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Zone {
    /// Saturacion a lo ancho y brillo a lo alto.
    Square,
    Hue,
    Alpha,
    Swatch(usize),
}

/// Un selector de color abierto.
pub struct Palette {
    alpha: bool,
    p3: bool,
    /// Tono (0 a 360), saturacion, brillo y opacidad (0 a 1).
    hsva: [f32; 4],
    /// El valor que dicen `hsva`: si el campo tiene otro, lo cambio un script.
    written: String,
    /// Donde esta el teclado.
    pub zone: Zone,
    /// Lo que se arrastra.
    pub drag: Option<Zone>,
    swatches: Vec<String>,
}

fn space(p3: bool) -> ColorSpace {
    if p3 { ColorSpace::DisplayP3 } else { ColorSpace::Srgb }
}

fn parse(value: &str) -> AbsColor {
    Color::parse_detached(value).map_or(AbsColor::BLACK, |c| c.resolve(AbsColor::BLACK))
}

/// De rojo, verde y azul a tono, saturacion y brillo.
fn hsv([r, g, b]: [f32; 3]) -> [f32; 3] {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d <= 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    [h, if max <= 0.0 { 0.0 } else { d / max }, max]
}

fn rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let channel = |n: f32| {
        let k = (n + h / 60.0).rem_euclid(6.0);
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    [channel(5.0), channel(3.0), channel(1.0)]
}

impl Palette {
    /// El del campo `n`, cuyo valor es `value`.
    pub fn new(doc: &Document, n: NodeId, value: &str) -> Palette {
        let alpha = doc.attr(n, "alpha").is_some();
        let p3 = doc.attr(n, "colorspace").is_some_and(|c| c.eq_ignore_ascii_case("display-p3"));
        let swatches = suggest::colors(doc, n, alpha, p3, MAX_SWATCHES);
        let mut palette = Palette { alpha, p3, hsva: [0.0, 0.0, 0.0, 1.0], written: String::new(), zone: Zone::Square, drag: None, swatches };
        palette.sync(value);
        palette
    }

    /// Toma el valor del campo si no es el que ya dice.
    pub fn sync(&mut self, value: &str) {
        if self.written != value {
            let color = parse(value);
            let c = color.convert(space(self.p3)).c.map(|v| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) });
            let [h, s, v] = hsv(c);
            self.hsva = [h, s, v, if color.alpha.is_nan() { 0.0 } else { color.alpha.clamp(0.0, 1.0) }];
            self.written = value.to_string();
        }
    }

    /// El color de un tono, saturacion, brillo y opacidad.
    fn color(&self, h: f32, s: f32, v: f32, a: f32) -> AbsColor {
        AbsColor::new(space(self.p3), rgb(h, s, v), a)
    }

    /// Lo escribe en el valor del campo.
    fn write(&mut self) -> Outcome {
        let [h, s, v, a] = self.hsva;
        self.written = self.color(h, s, v, a).in_well(self.alpha, self.p3);
        Outcome { set: Some(self.written.clone()), end: None }
    }

    fn swatch_rows(&self) -> usize {
        self.swatches.len().div_ceil(PER_ROW)
    }

    fn size(&self) -> (f32, f32) {
        let alpha = if self.alpha { BAR + GAP } else { 0.0 };
        let rows = self.swatch_rows() as f32;
        let swatches = if rows > 0.0 { GAP + rows * (SWATCH + 4.0) - 4.0 } else { 0.0 };
        (WIDE + 2.0 * PAD, SQUARE + GAP + BAR + GAP + alpha + PREVIEW + swatches + 2.0 * PAD)
    }

    /// La caja de la parte `zone` en el selector `rect`.
    fn zone_rect(&self, rect: Rect, zone: Zone) -> Rect {
        let (x, y) = (rect.x + PAD, rect.y + PAD);
        let hue = y + SQUARE + GAP;
        let alpha = if self.alpha { BAR + GAP } else { 0.0 };
        match zone {
            Zone::Square => Rect::new(x, y, WIDE, SQUARE),
            Zone::Hue => Rect::new(x, hue, WIDE, BAR),
            Zone::Alpha => Rect::new(x, hue + BAR + GAP, WIDE, BAR),
            Zone::Swatch(i) => {
                let top = hue + BAR + GAP + alpha + PREVIEW + GAP;
                Rect::new(x + (i % PER_ROW) as f32 * (SWATCH + 4.0), top + (i / PER_ROW) as f32 * (SWATCH + 4.0), SWATCH, SWATCH)
            }
        }
    }

    fn zones(&self) -> impl Iterator<Item = Zone> + '_ {
        let fixed = [Some(Zone::Square), Some(Zone::Hue), self.alpha.then_some(Zone::Alpha)];
        fixed.into_iter().flatten().chain((0..self.swatches.len()).map(Zone::Swatch))
    }

    /// Lo que se ve junto a `field`; `None` si no cabe entero en el viewport.
    pub fn show(&self, field: Rect, viewport: (f32, f32)) -> Option<Shown> {
        let rect = place(self.size(), field, viewport)?;
        let item = |zone| Item { rect: self.zone_rect(rect, zone), act: Some(Act::Color(zone)), ..Item::default() };
        Some(Shown { rect, items: self.zones().map(item).collect(), focus: None, bar: None })
    }

    /// El raton pulsa la parte `zone` en `(x, y)`.
    pub fn press_at(&mut self, zone: Zone, rect: Rect, x: f32, y: f32) -> Outcome {
        self.zone = zone;
        // Elegir una muestra cierra, como en Chrome.
        if let Zone::Swatch(i) = zone {
            return Outcome { end: Some(End::Commit), ..self.take(i) };
        }
        self.drag = Some(zone);
        self.drag_to(rect, x, y)
    }

    /// El raton arrastra lo pulsado, aunque haya salido de ello.
    pub fn drag_to(&mut self, rect: Rect, x: f32, y: f32) -> Outcome {
        let Some(zone) = self.drag else { return Outcome::default() };
        let r = self.zone_rect(rect, zone);
        let across = ((x - r.x) / r.w).clamp(0.0, 1.0);
        match zone {
            Zone::Square => (self.hsva[1], self.hsva[2]) = (across, 1.0 - ((y - r.y) / r.h).clamp(0.0, 1.0)),
            Zone::Hue => self.hsva[0] = across * 360.0,
            Zone::Alpha => self.hsva[3] = across,
            Zone::Swatch(_) => {}
        }
        self.write()
    }

    /// El campo pasa a la muestra `i`.
    fn take(&mut self, i: usize) -> Outcome {
        let Some(value) = self.swatches.get(i).cloned() else { return Outcome::default() };
        self.sync(&value);
        Outcome { set: Some(value), end: None }
    }

    /// Una tecla: las flechas mueven lo que tenga el teclado (Re Pag y Av Pag, de diez en diez) y
    /// el tabulador pasa a lo siguiente.
    pub fn press(&mut self, press: Press) -> Outcome {
        match press {
            Press::Escape => Outcome { set: None, end: Some(End::Restore) },
            Press::Enter => {
                let mut out = if let Zone::Swatch(i) = self.zone { self.take(i) } else { Outcome::default() };
                out.end = Some(End::Commit);
                out
            }
            Press::Space => match self.zone {
                Zone::Swatch(i) => self.take(i),
                _ => Outcome::default(),
            },
            Press::Tab { back } => {
                // Las muestras son una sola parada.
                let mut stops: Vec<Zone> = self.zones().filter(|z| !matches!(z, Zone::Swatch(i) if *i > 0)).collect();
                if back {
                    stops.reverse();
                }
                let now = if matches!(self.zone, Zone::Swatch(_)) { Zone::Swatch(0) } else { self.zone };
                let at = stops.iter().position(|z| *z == now).map_or(0, |i| (i + 1) % stops.len());
                self.zone = stops[at];
                Outcome::default()
            }
            Press::Move(m) => self.step(m),
        }
    }

    fn step(&mut self, m: Move) -> Outcome {
        let (across, up, big) = match m {
            Move::Left => (-1.0, 0.0, 1.0),
            Move::Right => (1.0, 0.0, 1.0),
            Move::Up => (0.0, 1.0, 1.0),
            Move::Down => (0.0, -1.0, 1.0),
            Move::PageUp => (0.0, 1.0, 10.0),
            Move::PageDown => (0.0, -1.0, 10.0),
            Move::Home => (-1.0, 0.0, 1000.0),
            Move::End => (1.0, 0.0, 1000.0),
        };
        let add = |v: f32, d: f32| (v + d * big / 100.0).clamp(0.0, 1.0);
        match self.zone {
            Zone::Square => (self.hsva[1], self.hsva[2]) = (add(self.hsva[1], across), add(self.hsva[2], up)),
            Zone::Hue => self.hsva[0] = (self.hsva[0] + (across + up) * big).clamp(0.0, 360.0),
            Zone::Alpha => self.hsva[3] = add(self.hsva[3], across + up),
            Zone::Swatch(i) => {
                let by = (across as isize) - (up as isize) * PER_ROW as isize;
                let to = i.saturating_add_signed(by).min(self.swatches.len().saturating_sub(1));
                self.zone = Zone::Swatch(to);
                return Outcome::default();
            }
        }
        self.write()
    }

    /// Lo que se pinta del selector `rect`.
    pub fn draw(&self, rect: Rect, look: Look) -> Vec<Op> {
        let [paper, ink, _, edge, ..] = look.colors();
        let shown = |c: AbsColor| -> (Rgb, u8) {
            let [r, g, b, a] = c.to_rgba8();
            ((r, g, b), a)
        };
        let opaque = |h, s, v| shown(self.color(h, s, v, 1.0)).0;
        let [h, s, v, a] = self.hsva;
        let mut ops = vec![Op::Fill(rect, look.radius(), paper), Op::Line(rect, look.radius(), 1.0, edge)];
        let square = self.zone_rect(rect, Zone::Square);
        ops.push(Op::Shade(square, vec![(0.0, (255, 255, 255), 255), (1.0, opaque(h, 1.0, 1.0), 255)], false));
        ops.push(Op::Shade(square, vec![(0.0, (0, 0, 0), 0), (1.0, (0, 0, 0), 255)], true));
        let hue = self.zone_rect(rect, Zone::Hue);
        ops.push(Op::Shade(hue, (0u8..7).map(|i| (f32::from(i) / 6.0, opaque(f32::from(i) * 60.0, 1.0, 1.0), 255)).collect(), false));
        let knob = |ops: &mut Vec<Op>, x: f32, y: f32| {
            let at = Rect::new(x - 6.0, y - 6.0, 12.0, 12.0);
            ops.push(Op::Line(at, 6.0, 3.0, (0, 0, 0)));
            ops.push(Op::Line(Rect::new(at.x + 1.0, at.y + 1.0, 10.0, 10.0), 5.0, 1.0, (255, 255, 255)));
        };
        knob(&mut ops, square.x + s * square.w, square.y + (1.0 - v) * square.h);
        knob(&mut ops, hue.x + h / 360.0 * hue.w, hue.y + hue.h / 2.0);
        if self.alpha {
            let bar = self.zone_rect(rect, Zone::Alpha);
            checker(&mut ops, bar);
            ops.push(Op::Shade(bar, vec![(0.0, opaque(h, s, v), 0), (1.0, opaque(h, s, v), 255)], false));
            knob(&mut ops, bar.x + a * bar.w, bar.y + bar.h / 2.0);
        }
        // El color de ahora y como se escribe.
        let below = self.zone_rect(rect, if self.alpha { Zone::Alpha } else { Zone::Hue }).bottom() + GAP;
        let preview = Rect::new(rect.x + PAD, below, PREVIEW, PREVIEW);
        let (color, opacity) = shown(self.color(h, s, v, if self.alpha { a } else { 1.0 }));
        checker(&mut ops, preview);
        ops.push(Op::Shade(preview, vec![(0.0, color, opacity), (1.0, color, opacity)], false));
        ops.push(Op::Line(preview, 0.0, 1.0, edge));
        ops.push(Op::Text(preview.right() + 8.0, preview.y + 16.0, self.written.clone(), ink));
        for (i, value) in self.swatches.iter().enumerate() {
            let at = self.zone_rect(rect, Zone::Swatch(i));
            let (color, opacity) = shown(parse(value));
            checker(&mut ops, at);
            ops.push(Op::Shade(at, vec![(0.0, color, opacity), (1.0, color, opacity)], false));
            ops.push(Op::Line(at, 0.0, 1.0, edge));
        }
        // El anillo del teclado.
        let f = self.zone_rect(rect, self.zone);
        ops.push(Op::Line(Rect::new(f.x - 3.0, f.y - 3.0, f.w + 6.0, f.h + 6.0), 4.0, 2.0, ink));
        ops
    }
}

/// El ajedrezado que deja ver la transparencia.
fn checker(ops: &mut Vec<Op>, at: Rect) {
    ops.push(Op::Fill(at, 0.0, (255, 255, 255)));
    let (columns, rows) = ((at.w / CHECKER).ceil() as usize, (at.h / CHECKER).ceil() as usize);
    for (i, j) in (0..columns).flat_map(|i| (0..rows).map(move |j| (i, j))).filter(|(i, j)| (i + j) % 2 == 1) {
        let (x, y) = (at.x + i as f32 * CHECKER, at.y + j as f32 * CHECKER);
        ops.push(Op::Fill(Rect::new(x, y, CHECKER.min(at.right() - x), CHECKER.min(at.bottom() - y)), 0.0, (204, 204, 204)));
    }
}

#[cfg(test)]
mod tests;
