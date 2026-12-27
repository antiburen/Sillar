//! Campos de fecha y hora en la pagina: lo que miden, como se pintan y que parte se pulsa. Sus
//! partes y su valor son de [`crate::moment`].

use crate::controls::{ascent_descent, content_box, label, measure};
use crate::forms::{self, Forms, Kind};
use crate::moment::{Moment, MomentType, Piece, wants_seconds};
use crate::paint::Painter;
use crate::view::View;
use sillar_css::ComputedStyle;
use sillar_dom::{Document, NodeId};
use sillar_gfx::{BorderSide, BorderStyle, Color, Radii};
use sillar_layout::{NaturalSize, Rect as LRect};
use sillar_text::TextShaper;

/// Fondo de la parte elegida.
const CHOSEN: Color = Color::rgb(25, 103, 210);

/// Un trozo colocado: `part` es su posicion entre las partes editables.
struct Spot {
    part: Option<usize>,
    text: String,
    x: f32,
    width: f32,
}

/// Lo escrito en un campo; si aun no esta dado de alta, lo que dicen sus atributos.
fn state(doc: &Document, n: NodeId, forms: &Forms) -> Option<(Moment, MomentType, bool)> {
    forms.moment(doc, n).or_else(|| {
        let Kind::Moment(ty) = Kind::of(doc, n)? else { return None };
        let value = doc.attr(n, "value").unwrap_or("");
        let mut m = Moment::default();
        m.sync(ty, &forms.moment_style(), value);
        Some((m, ty, wants_seconds(doc.attr(n, "step"), value)))
    })
}

/// Las partes puestas una detras de otra; las editables, con un pixel a cada lado (Chrome).
fn spots(shaper: &TextShaper, st: &ComputedStyle, forms: &Forms, m: &Moment, ty: MomentType, seconds: bool) -> Vec<Spot> {
    let style = forms.moment_style();
    let (mut x, mut fields) = (0.0, 0);
    let pieces = style.pieces(ty, seconds);
    pieces
        .into_iter()
        .map(|piece| {
            let (part, text) = match piece {
                Piece::Field(f) => {
                    fields += 1;
                    (Some(fields - 1), m.text(ty, &style, f))
                }
                Piece::Fixed(s) => (None, s.to_string()),
            };
            let width = measure(shaper, st, &text) + if part.is_some() { 2.0 } else { 0.0 };
            let spot = Spot { part, text, x, width };
            x += width;
            spot
        })
        .collect()
}

/// Lo que miden las partes con su icono, como en Chrome: con solo horas el campo es mas alto.
pub(crate) fn natural_size(doc: &Document, n: NodeId, st: &ComputedStyle, shaper: &TextShaper, forms: &Forms, line: f32) -> Option<NaturalSize> {
    let (m, ty, seconds) = state(doc, n, forms)?;
    let text = spots(shaper, st, forms, &m, ty, seconds).last().map_or(0.0, |s| s.x + s.width);
    let em = st.font.font_size.0;
    let clock = ty == MomentType::Time;
    let icon = (2.2 * em).round() + if clock { -1.0 } else { 3.0 };
    let height = line.max((em * if clock { 1.5 } else { 1.25 }).round());
    let (a, d) = ascent_descent(shaper, st);
    let base = ((height - a - d) / 2.0).floor() + a;
    Some(NaturalSize { centered: true, ..NaturalSize::control((text + icon).round(), height, Some(base)) })
}

pub(crate) fn paint(p: &mut Painter, n: NodeId, st: &ComputedStyle, rect: LRect, color: Color) {
    let shaper = p.v.shared.shaper();
    let (spots, active, clock) = {
        let forms = p.v.shared.forms.borrow();
        let Some((m, ty, seconds)) = state(p.doc, n, &forms) else { return };
        (spots(&shaper, st, &forms, &m, ty, seconds), m.active, ty == MomentType::Time)
    };
    let (a, d) = ascent_descent(&shaper, st);
    let baseline = rect.y + ((rect.h - a - d) / 2.0).floor() + a;
    let focused = p.v.ui.focus == Some(n) && p.v.ui.window_focus;
    let depth = p.rec.depth();
    p.rec.push_clip(p.snap(rect), Radii::default());
    for spot in &spots {
        let chosen = focused && spot.part == Some(active);
        if chosen {
            let back = p.snap(LRect::new(rect.x + spot.x, baseline - a, spot.width, a + d));
            p.rec.rect(back, CHOSEN);
        }
        let x = rect.x + spot.x + if spot.part.is_some() { 1.0 } else { 0.0 };
        label(p, st, &spot.text, x, baseline, if chosen { Color::WHITE } else { color });
    }
    // Como Chrome, un campo desactivado no lo ensena.
    if !forms::disabled(p.doc, n) {
        icon(p, rect, st.font.font_size.0, clock, color);
    }
    p.rec.pop_to(depth);
}

/// El reloj o el calendario del final del campo.
fn icon(p: &mut Painter, rect: LRect, em: f32, clock: bool, color: Color) {
    let side = (em * 0.9).round();
    let (x, y) = (rect.right() - 3.0 - side, rect.y + ((rect.h - side) / 2.0).floor());
    let edge = [BorderSide { width: p.line(1.0), color, style: BorderStyle::Solid }; 4];
    let fill = |p: &mut Painter, r: LRect| {
        let r = p.snap(r);
        p.rec.rect(r, color);
    };
    if clock {
        let face = p.snap(LRect::new(x, y, side, side));
        p.rec.border(face, Radii::uniform(side / 2.0 * p.s), edge);
        let (cx, cy) = (x + (side / 2.0).floor(), y + (side / 2.0).floor());
        fill(p, LRect::new(cx, cy - side / 4.0, 1.0, side / 4.0 + 1.0));
        fill(p, LRect::new(cx, cy, side / 4.0, 1.0));
    } else {
        let sheet = p.snap(LRect::new(x, y + 1.0, side, side - 1.0));
        p.rec.border(sheet, Radii::default(), edge);
        fill(p, LRect::new(x, y + 1.0, side, side / 4.0));
        fill(p, LRect::new(x + side / 6.0, y, side / 6.0, 2.0));
        fill(p, LRect::new(x + side - side / 3.0, y, side / 6.0, 2.0));
    }
}

/// La parte editable que hay en `x`, o la mas cercana si cae entre dos. `None` sobre el icono.
pub(crate) fn part_at(v: &View, doc: &Document, n: NodeId, x: f32) -> Option<usize> {
    let (content, st) = content_box(v, n)?;
    let forms = v.shared.forms.borrow();
    let (m, ty, seconds) = state(doc, n, &forms)?;
    let spots = spots(&v.shared.shaper(), &st, &forms, &m, ty, seconds);
    let at = x - content.x;
    if at > spots.last().map_or(0.0, |s| s.x + s.width) {
        return None;
    }
    let distance = |s: &Spot| (s.x - at).max(at - s.x - s.width).max(0.0);
    spots.iter().filter(|s| s.part.is_some()).min_by(|a, b| distance(a).total_cmp(&distance(b)))?.part
}
