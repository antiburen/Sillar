//! Llevar algo a la vista (CSSOM View, "scroll a target into view" y su "determine the
//! scroll-into-view position").

use crate::Rect;
use sillar_css::ComputedStyle;
use sillar_css::values::{AutoLength, Direction, WritingMode};

/// Donde queda, en un eje, lo que se lleva a la vista.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Nearest,
    Start,
    Center,
    End,
    /// En medio si no se ve entero; si se ve, no se mueve (`scrollIntoViewIfNeeded`).
    CenterIfNeeded,
}

impl Align {
    /// Un `ScrollLogicalPosition`, o el `center-if-needed` propio de `scrollIntoViewIfNeeded`.
    pub fn parse(word: &str) -> Self {
        match word {
            "start" => Self::Start,
            "center" => Self::Center,
            "end" => Self::End,
            "center-if-needed" => Self::CenterIfNeeded,
            _ => Self::Nearest,
        }
    }
}

/// Cuanto hay que desplazar la caja de `scroller` para ver `target` en `port` (los dos en las mismas
/// coordenadas). `block` e `inline` siguen el modo de escritura y la direccion de `writing`; el
/// `scroll-padding` de `scroller` encoge la zona util y el `scroll-margin` de `of` agranda el destino.
pub fn into_view(
    mut port: Rect,
    mut target: Rect,
    scroller: Option<&ComputedStyle>,
    writing: Option<&ComputedStyle>,
    of: Option<&ComputedStyle>,
    (block, inline): (Align, Align),
) -> (f32, f32) {
    if let Some(m) = scroller.map(|s| &s.misc) {
        let side = |v: &AutoLength, base: f32| match v {
            AutoLength::Length(l) => l.resolve(base).max(0.0),
            AutoLength::Auto => 0.0,
        };
        let (t, b) = (side(&m.scroll_padding_top, port.h), side(&m.scroll_padding_bottom, port.h));
        let (l, r) = (side(&m.scroll_padding_left, port.w), side(&m.scroll_padding_right, port.w));
        port = Rect::new(port.x + l, port.y + t, (port.w - l - r).max(0.0), (port.h - t - b).max(0.0));
    }
    if let Some(m) = of.map(|s| &s.misc) {
        let (t, b, l, r) = (m.scroll_margin_top.0, m.scroll_margin_bottom.0, m.scroll_margin_left.0, m.scroll_margin_right.0);
        target = Rect::new(target.x - l, target.y - t, (target.w + l + r).max(0.0), (target.h + t + b).max(0.0));
    }
    let (mode, rtl) = writing.map_or((WritingMode::HorizontalTb, false), |s| (s.text.writing_mode, s.text.direction == Direction::Rtl));
    // Si el eje del bloque es el horizontal, y si cada eje crece hacia atras.
    let (block_on_x, block_back, inline_back) = match mode {
        WritingMode::HorizontalTb => (false, false, rtl),
        WritingMode::VerticalRl | WritingMode::SidewaysRl => (true, true, rtl),
        WritingMode::VerticalLr => (true, false, rtl),
        WritingMode::SidewaysLr => (true, false, !rtl),
    };
    let (mut x, mut y) = ((inline, inline_back), (block, block_back));
    if block_on_x {
        (x, y) = (y, x);
    }
    (axis((target.x, target.w), (port.x, port.w), x), axis((target.y, target.h), (port.y, port.h), y))
}

fn axis((lo, len): (f32, f32), (p0, plen): (f32, f32), (to, back): (Align, bool)) -> f32 {
    // Un eje que crece hacia atras se mide en un espejo.
    let (lo, p0) = if back { (-(lo + len), -(p0 + plen)) } else { (lo, p0) };
    // Lo que separa los bordes del principio y los del final.
    let (start, end) = (lo - p0, lo + len - (p0 + plen));
    let seen = start >= 0.0 && end <= 0.0;
    let d = match to {
        Align::Start => start,
        Align::End => end,
        Align::Nearest | Align::CenterIfNeeded if seen => 0.0,
        Align::Center | Align::CenterIfNeeded => (start + end) / 2.0,
        // Si ya cubre la zona entera no se mueve; si no, el borde que menos la mueve sin salirse.
        Align::Nearest if start < 0.0 && end > 0.0 => 0.0,
        Align::Nearest if (start < 0.0) == (len <= plen) => start,
        Align::Nearest => end,
    };
    if back { -d } else { d }
}
