//! Lineas de tiempo de las animaciones: `animation-duration`, `animation-timeline`, `timeline-scope` y las
//! `scroll-timeline-*` (scroll-animations-1).

use crate::context::Ctx;
use crate::parser::Parser;
use crate::util::lower;
use crate::values::{CssValue, Ident, Time, keywords, write_joined};
use std::rc::Rc;

/// `animation-duration`: sin valor es `auto`, el inicial. Con el reloj vale lo que `0s`; con una
/// linea de desplazamiento, la linea entera.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct AnimationDuration(pub Option<Time>);

impl AnimationDuration {
    pub const AUTO: Self = Self(None);
}

impl CssValue for AnimationDuration {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        if p.keyword("auto") {
            return Some(Self::AUTO);
        }
        Time::parse_duration(p, cx).map(|t| Self(Some(t)))
    }

    fn write(&self, out: &mut String) {
        match self.0 {
            None => out.push_str("auto"),
            Some(t) => t.write(out),
        }
    }
}

keywords! {
    /// De que caja sale `scroll()`.
    Scroller { Nearest = "nearest", Root = "root", Itself = "self" }
    TimelineAxis { Block = "block", Inline = "inline", X = "x", Y = "y" }
}

/// Identificador con dos guiones: el nombre de una linea de tiempo.
fn dashed(p: &mut Parser) -> Option<Ident> {
    p.attempt(|p| Ident::custom(p, &[]).filter(|i| i.0.starts_with("--")))
}

/// Un elemento de `animation-timeline`.
#[derive(Clone, PartialEq, Debug)]
pub enum AnimationTimeline {
    /// El reloj del documento.
    Auto,
    /// Sin linea: la animacion no hace nada.
    None,
    Name(Ident),
    Scroll(Scroller, TimelineAxis),
}

impl CssValue for AnimationTimeline {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        if p.keyword("auto") {
            return Some(Self::Auto);
        }
        if p.keyword("none") {
            return Some(Self::None);
        }
        if let Some(name) = dashed(p) {
            return Some(Self::Name(name));
        }
        p.attempt(|p| {
            let mut args = p.function("scroll")?;
            let (mut scroller, mut axis) = (None, None);
            while !args.at_end() {
                if scroller.is_none()
                    && let Some(s) = Scroller::parse(&mut args, cx)
                {
                    scroller = Some(s);
                } else if axis.is_none()
                    && let Some(a) = TimelineAxis::parse(&mut args, cx)
                {
                    axis = Some(a);
                } else {
                    return None;
                }
            }
            Some(Self::Scroll(scroller.unwrap_or(Scroller::Nearest), axis.unwrap_or(TimelineAxis::Block)))
        })
    }

    fn write(&self, out: &mut String) {
        match self {
            Self::Auto => out.push_str("auto"),
            Self::None => out.push_str("none"),
            Self::Name(n) => n.write(out),
            Self::Scroll(scroller, axis) => {
                out.push_str("scroll(");
                if *scroller != Scroller::Nearest {
                    out.push_str(scroller.as_str());
                }
                if *axis != TimelineAxis::Block {
                    if *scroller != Scroller::Nearest {
                        out.push(' ');
                    }
                    out.push_str(axis.as_str());
                }
                out.push(')');
            }
        }
    }
}

/// Un elemento de `scroll-timeline-name`: `none` o un nombre.
#[derive(Clone, PartialEq, Debug)]
pub struct TimelineName(pub Option<Ident>);

impl CssValue for TimelineName {
    fn parse(p: &mut Parser, _: &Ctx) -> Option<Self> {
        if p.keyword("none") {
            return Some(Self(None));
        }
        dashed(p).map(|n| Self(Some(n)))
    }

    fn write(&self, out: &mut String) {
        match &self.0 {
            None => out.push_str("none"),
            Some(n) => n.write(out),
        }
    }
}

/// `timeline-scope`: los nombres de linea que no salen del subarbol (scroll-animations-1,
/// apendice B).
#[derive(Clone, PartialEq, Debug)]
pub enum TimelineScope {
    None,
    All,
    Names(Rc<[Ident]>),
}

impl TimelineScope {
    pub fn covers(&self, name: &str) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Names(names) => names.iter().any(|n| &*n.0 == name),
        }
    }
}

impl CssValue for TimelineScope {
    fn parse(p: &mut Parser, _: &Ctx) -> Option<Self> {
        if p.keyword("none") {
            return Some(Self::None);
        }
        if p.keyword("all") {
            return Some(Self::All);
        }
        p.comma_list(dashed).map(|names| Self::Names(names.into()))
    }

    fn write(&self, out: &mut String) {
        match self {
            Self::None => out.push_str("none"),
            Self::All => out.push_str("all"),
            Self::Names(names) => write_joined(names, ", ", out),
        }
    }
}
