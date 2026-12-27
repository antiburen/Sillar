//! `font-size-adjust` (css-fonts-5), `font-stretch` y `font-synthesis` (css-fonts-4).

use crate::calc::{Range, Unit, parse_number, parse_numeric};
use crate::context::Ctx;
use crate::parser::Parser;
use crate::util::{lower, write_number, write_unit};
use crate::values::{CssValue, FontAdjustMetric, keywords, mix};

// Las partes de `font-synthesis` que se cumplen: la negrita, la inclinacion y las versalitas. No se
// simulan voladitas, asi que `position` no tiene longhand.
keywords! {
    FontSynthesisWeight { Auto = "auto", None = "none" }
    FontSynthesisStyle { Auto = "auto", None = "none", ObliqueOnly = "oblique-only" }
    FontSynthesisSmallCaps { Auto = "auto", None = "none" }
}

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

/// Anchura de la fuente en porcentaje (100 = normal).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FontStretch(pub f32);

/// Las anchuras con nombre (css-fonts-4 2.3).
const STRETCHES: [(&str, f32); 9] = [
    ("ultra-condensed", 50.0),
    ("extra-condensed", 62.5),
    ("condensed", 75.0),
    ("semi-condensed", 87.5),
    ("normal", 100.0),
    ("semi-expanded", 112.5),
    ("expanded", 125.0),
    ("extra-expanded", 150.0),
    ("ultra-expanded", 200.0),
];

impl FontStretch {
    pub(crate) fn keyword(p: &mut Parser) -> Option<Self> {
        p.attempt(|p| {
            let name = lower(p.ident()?);
            STRETCHES.iter().find(|s| s.0 == &*name).map(|s| Self(s.1))
        })
    }

    pub(crate) fn name(self) -> Option<&'static str> {
        STRETCHES.iter().find(|s| s.1 == self.0).map(|s| s.0)
    }
}

impl CssValue for FontStretch {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        Self::keyword(p).or_else(|| {
            p.attempt(|p| {
                let n = parse_numeric(p, cx).filter(|n| n.unit == Unit::Percent)?;
                n.value().filter(|v| *v >= 0.0).map(Self)
            })
        })
    }
    fn write(&self, out: &mut String) {
        write_unit(self.0, "%", out);
    }
    fn lerp(&self, o: &Self, t: f32) -> Option<Self> {
        Some(Self(mix(self.0, o.0, t).max(0.0)))
    }
    fn add(&self, o: &Self) -> Option<Self> {
        Some(Self(self.0 + o.0))
    }
}
