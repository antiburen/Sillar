//! `text-box-trim` en bloques (css-inline-3): la primera y la ultima linea se recortan hasta las
//! metricas de `text-box-edge`.

use crate::engine::Engine;
use crate::geom::snap;
use crate::text::FontStyleInfo;
use crate::tree::{Kind, NONE, flag::*};
use sillar_css::ComputedStyle;
use sillar_css::values::*;

/// Cajas que se miran como mucho buscando la primera o la ultima linea de un nivel.
const MAX_LOOKED: u32 = 4096;

impl Engine<'_> {
    /// Si hay que recortar el principio de la primera linea de `b` y el final de la ultima: lo
    /// pide el o un antepasado del que esas lineas son las primeras o las ultimas.
    pub(super) fn line_trims(&self, b: u32) -> (bool, bool) {
        // Sin ninguna caja que lo pida no se mira nada.
        if !self.t.trims {
            return (false, false);
        }
        (self.trims_edge(b, false), self.trims_edge(b, true))
    }

    fn trims_edge(&self, b: u32, end: bool) -> bool {
        let mut cur = b;
        loop {
            let x = self.t.b(cur);
            let trim = x.style().misc.text_box_trim;
            if if end { trim.end() } else { trim.start() } {
                return true;
            }
            // Flotados, absolutos, atomicos y elementos flexibles o de rejilla y celdas no estan
            // en las lineas de su padre.
            if x.is(FLOAT | OOF | INLINE_LEVEL | ITEM | CELL | CAPTION) || x.host == NONE {
                return false;
            }
            // Relleno o borde entre quien lo pide y la linea: no hay efecto.
            let (padding, border) = block_edges(x.style(), end);
            if padding || border {
                return false;
            }
            let mut siblings = self.t.b(x.host).flow.iter().copied();
            let mut left = MAX_LOOKED;
            let mut has = |c: &u32| self.has_lines(*c, 0, &mut left);
            let outer = if end { siblings.rev().find(&mut has) } else { siblings.find(&mut has) };
            if outer != Some(cur) {
                return false;
            }
            cur = x.host;
        }
    }

    /// Si tiene alguna linea suya o de un bloque en flujo.
    fn has_lines(&self, b: u32, depth: u32, left: &mut u32) -> bool {
        let x = self.t.b(b);
        if *left == 0 || x.is(FLOAT | OOF | MARKER_OUT) || x.kind != Kind::Block {
            return false;
        }
        *left -= 1;
        x.is(IFC) || depth < 64 && x.flow.iter().any(|&c| self.has_lines(c, depth + 1, left))
    }
}

/// Si tiene relleno o borde en ese extremo del eje de bloques.
fn block_edges(st: &ComputedStyle, end: bool) -> (bool, bool) {
    let s = &st.surround;
    let (padding, border) = if end { (&s.padding_bottom, s.border_bottom_width) } else { (&s.padding_top, s.border_top_width) };
    (!padding.is_zero(), border.0 > 0.0)
}

/// Lo que ocupa el contenido de una caja en linea por encima y por debajo de su linea base.
pub(super) fn content_box(st: &ComputedStyle, font: &FontStyleInfo) -> (f32, f32) {
    let trim = st.misc.text_box_trim;
    if trim == TextBoxTrim::None {
        return (font.ascent, font.descent);
    }
    let (over, under) = edge_metrics(st, font);
    (if trim.start() { snap(over) } else { font.ascent }, if trim.end() { snap(under) } else { font.descent })
}

/// Cuanto queda por encima y por debajo de la linea base en la caja recortada segun
/// `text-box-edge` y la fuente.
pub(super) fn edge_metrics(st: &ComputedStyle, font: &FontStyleInfo) -> (f32, f32) {
    // `auto` sigue a `line-fit-edge`, que no esta: vale `text`.
    let (over, under) = st.rare.text_box_edge.0.unwrap_or((OverEdge::Text, UnderEdge::Text));
    // Sin tabla `BASE`, las lineas ideograficas son las del cuadrado `em`.
    let em_over = font.size * font.ascent / (font.ascent + font.descent).max(1.0);
    let over = match over {
        OverEdge::Text => font.ascent,
        OverEdge::Cap => font.cap_height,
        OverEdge::Ex => font.x_height,
        OverEdge::Ideographic | OverEdge::IdeographicInk => em_over,
    };
    let under = match under {
        UnderEdge::Text => font.descent,
        UnderEdge::Alphabetic => 0.0,
        UnderEdge::Ideographic | UnderEdge::IdeographicInk => font.size - em_over,
    };
    (over, under)
}
