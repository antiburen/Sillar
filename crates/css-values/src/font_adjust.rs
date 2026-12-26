//! `font-size-adjust` (css-fonts-5).

use crate::calc::{Range, parse_number};
use crate::context::Ctx;
use crate::parser::Parser;
use crate::util::write_number;
use crate::values::{CssValue, FontAdjustMetric, mix};

/// `font-size-adjust` (css-fonts-5): cuanto ha de medir, en partes del tamano de fuente, una
/// medida de la fuente que se pinte.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FontSizeAdjust {
    None,
    /// Lo que mida en la primera fuente disponible: al computar pasa a ser su numero.
    FromFont(FontAdjustMetric),
    Number(FontAdjustMetric, f32),
}

impl CssValue for FontSizeAdjust {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        if p.keyword("none") {
            return Some(Self::None);
        }
        let metric = p.attempt(|p| FontAdjustMetric::parse(p, cx)).unwrap_or(FontAdjustMetric::ExHeight);
        if p.keyword("from-font") {
            return Some(Self::FromFont(metric));
        }
        parse_number(p, cx, Range::NonNegative).map(|v| Self::Number(metric, v))
    }
    fn write(&self, out: &mut String) {
        let metric = match self {
            Self::None => return out.push_str("none"),
            Self::FromFont(m) | Self::Number(m, _) => *m,
        };
        if metric != FontAdjustMetric::ExHeight {
            metric.write(out);
            out.push(' ');
        }
        match self {
            Self::Number(_, v) => write_number(*v, out),
            _ => out.push_str("from-font"),
        }
    }
    fn lerp(&self, o: &Self, t: f32) -> Option<Self> {
        match (self, o) {
            (Self::Number(m, a), Self::Number(n, b)) if m == n => Some(Self::Number(*m, mix(*a, *b, t).max(0.0))),
            _ => None,
        }
    }
    fn add(&self, o: &Self) -> Option<Self> {
        match (self, o) {
            (Self::Number(m, a), Self::Number(n, b)) if m == n => Some(Self::Number(*m, a + b)),
            _ => None,
        }
    }
}
