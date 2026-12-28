//! `position-try-order`, `position-try-fallbacks` y las reglas `@position-try`
//! (css-anchor-position-1). Elegir la alternativa es de `sillar-layout`.

use crate::anchor::{PositionArea, dashed};
use crate::context::Ctx;
use crate::declaration::DeclarationBlock;
use crate::parser::Parser;
use crate::properties::{ComputedStyle, LonghandId};
use crate::util::lower;
use crate::values::{CssValue, Ident, keywords, write_joined};
use std::rc::Rc;

/// Alternativas que se miran de una lista; las demas se analizan y se ignoran. La norma pide al
/// menos cinco: cada una cuesta una cascada y una colocacion.
pub const MAX_POSITION_TRIES: usize = 32;

keywords! {
    PositionTryOrder { Normal = "normal", MostWidth = "most-width", MostHeight = "most-height",
        MostBlockSize = "most-block-size", MostInlineSize = "most-inline-size" }
    /// Como dar la vuelta a un estilo.
    TryTactic { FlipBlock = "flip-block", FlipInline = "flip-inline", FlipStart = "flip-start",
        FlipX = "flip-x", FlipY = "flip-y" }
}

/// Una alternativa de `position-try-fallbacks`: una regla, vueltas o las dos; o una region.
// `Eq`: comparar dos listas que son la misma cuesta lo mismo sea cual sea su largo.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TryOption {
    pub name: Option<Ident>,
    pub tactics: Box<[TryTactic]>,
    pub area: Option<PositionArea>,
}

fn tactics(p: &mut Parser, cx: &Ctx) -> Vec<TryTactic> {
    let mut all = Vec::new();
    while let Some(t) = p.attempt(|p| TryTactic::parse(p, cx).filter(|t| !all.contains(t))) {
        all.push(t);
    }
    all
}

impl TryOption {
    fn parse_one(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        let mut name = dashed(p);
        let tactics = tactics(p, cx);
        if name.is_none() && !tactics.is_empty() {
            name = dashed(p);
        }
        let area = if name.is_none() && tactics.is_empty() { Some(PositionArea::parse_keywords(p)?) } else { None };
        Some(Self { name, tactics: tactics.into(), area })
    }
}

impl CssValue for TryOption {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        Self::parse_one(p, cx)
    }

    fn write(&self, out: &mut String) {
        if let Some(a) = &self.area {
            return a.write(out);
        }
        if let Some(n) = &self.name {
            n.write(out);
            if !self.tactics.is_empty() {
                out.push(' ');
            }
        }
        write_joined(&self.tactics, " ", out);
    }
}

/// `position-try-fallbacks`; vacia es `none`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PositionTryFallbacks(pub Rc<[TryOption]>);

impl PositionTryFallbacks {
    pub fn none() -> Self {
        Self([].into())
    }
}

impl CssValue for PositionTryFallbacks {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        if p.keyword("none") {
            return Some(Self::none());
        }
        p.comma_list(|p| TryOption::parse_one(p, cx)).map(|all| Self(all.into()))
    }

    fn write(&self, out: &mut String) {
        if self.0.is_empty() {
            return out.push_str("none");
        }
        write_joined(&self.0, ", ", out);
    }
}

/// El estilo que deja una regla `@position-try` sobre un elemento.
#[derive(Clone, PartialEq, Debug)]
pub struct PositionTryStyle {
    /// Las declaraciones de la regla: si cambian, se olvida la alternativa elegida.
    pub rule: Rc<DeclarationBlock>,
    pub style: Rc<ComputedStyle>,
}

/// La propiedad se puede declarar en `@position-try`.
pub fn allowed_in_position_try(id: LonghandId) -> bool {
    use LonghandId as L;
    let base = id.logical().map_or(id, |l| l.0);
    crate::anchor::allowed(base) != 0 || matches!(base, L::align_self | L::justify_self | L::position_anchor | L::position_area)
}

/// El nombre de una regla `@position-try`: un identificador con dos guiones.
pub fn position_try_name(p: &mut Parser) -> Option<Rc<str>> {
    let name = dashed(p).map(|n| n.0)?;
    Some(name)
}
