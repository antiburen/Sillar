//! Lineas de tiempo de las animaciones: `animation-duration`, `animation-timeline`,
//! `animation-range-*`, `timeline-scope`, `scroll-timeline-*` y `view-timeline-*`
//! (scroll-animations-1).

use crate::calc::LengthPercentage;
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
    /// Los tramos con nombre de una linea de vista (scroll-animations-1 3.1).
    TimelineRangeName {
        Cover = "cover",
        Contain = "contain",
        Entry = "entry",
        Exit = "exit",
        EntryCrossing = "entry-crossing",
        ExitCrossing = "exit-crossing",
        Scroll = "scroll",
    }
}

/// Un extremo de `animation-range`: `None` es `normal`; si no, un tramo con nombre o la linea
/// entera, y cuanto se avanza dentro de el.
#[derive(Clone, PartialEq, Debug)]
pub struct RangeBound(pub Option<(Option<TimelineRangeName>, LengthPercentage)>);

impl RangeBound {
    pub const NORMAL: Self = Self(None);

    /// `end` dice que porcentaje se calla tras un nombre: 100 % al final, 0 % al principio.
    fn parse_side(p: &mut Parser, cx: &Ctx, end: bool) -> Option<Self> {
        if p.keyword("normal") {
            return Some(Self::NORMAL);
        }
        if let Some(name) = TimelineRangeName::parse(p, cx) {
            let at = p.attempt(|p| LengthPercentage::parse(p, cx)).unwrap_or(Self::whole(end));
            return Some(Self(Some((Some(name), at))));
        }
        LengthPercentage::parse(p, cx).map(|at| Self(Some((None, at))))
    }

    fn whole(end: bool) -> LengthPercentage {
        LengthPercentage::Percent(if end { 100.0 } else { 0.0 })
    }

    fn write_side(&self, out: &mut String, end: bool) {
        match &self.0 {
            None => out.push_str("normal"),
            Some((None, at)) => at.write(out),
            Some((Some(name), at)) => {
                out.push_str(name.as_str());
                if *at != Self::whole(end) {
                    out.push(' ');
                    at.write(out);
                }
            }
        }
    }
}

/// `animation-range-start`.
#[derive(Clone, PartialEq, Debug)]
pub struct AnimationRangeStart(pub RangeBound);

impl CssValue for AnimationRangeStart {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        RangeBound::parse_side(p, cx, false).map(Self)
    }

    fn write(&self, out: &mut String) {
        self.0.write_side(out, false);
    }
}

/// `animation-range-end`.
#[derive(Clone, PartialEq, Debug)]
pub struct AnimationRangeEnd(pub RangeBound);

impl AnimationRangeEnd {
    /// El final que vale cuando la abreviatura solo da el principio.
    pub fn implied_by(start: &AnimationRangeStart) -> Self {
        match &start.0.0 {
            Some((Some(name), _)) => Self(RangeBound(Some((Some(*name), RangeBound::whole(true))))),
            _ => Self(RangeBound::NORMAL),
        }
    }
}

impl CssValue for AnimationRangeEnd {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        RangeBound::parse_side(p, cx, true).map(Self)
    }

    fn write(&self, out: &mut String) {
        self.0.write_side(out, true);
    }
}

/// Un elemento de `view-timeline-inset`: cuanto se mete cada borde de la zona visible; `None`
/// es `auto`, lo que diga `scroll-padding`.
#[derive(Clone, PartialEq, Debug)]
pub struct ViewInset {
    pub start: Option<LengthPercentage>,
    pub end: Option<LengthPercentage>,
}

impl ViewInset {
    pub const AUTO: Self = Self { start: None, end: None };

    fn parse_side(p: &mut Parser, cx: &Ctx) -> Option<Option<LengthPercentage>> {
        if p.keyword("auto") {
            return Some(None);
        }
        LengthPercentage::parse(p, cx).map(Some)
    }

    fn write_side(side: &Option<LengthPercentage>, out: &mut String) {
        match side {
            None => out.push_str("auto"),
            Some(v) => v.write(out),
        }
    }
}

impl CssValue for ViewInset {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        let start = Self::parse_side(p, cx)?;
        let end = p.attempt(|p| Self::parse_side(p, cx)).unwrap_or_else(|| start.clone());
        Some(Self { start, end })
    }

    fn write(&self, out: &mut String) {
        Self::write_side(&self.start, out);
        if self.end != self.start {
            out.push(' ');
            Self::write_side(&self.end, out);
        }
    }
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
    View(TimelineAxis, ViewInset),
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
        let view = p.attempt(|p| {
            let mut args = p.function("view")?;
            let (mut axis, mut inset) = (None, None);
            while !args.at_end() {
                if axis.is_none()
                    && let Some(a) = TimelineAxis::parse(&mut args, cx)
                {
                    axis = Some(a);
                } else if inset.is_none()
                    && let Some(i) = ViewInset::parse(&mut args, cx)
                {
                    inset = Some(i);
                } else {
                    return None;
                }
            }
            Some(Self::View(axis.unwrap_or(TimelineAxis::Block), inset.unwrap_or(ViewInset::AUTO)))
        });
        if view.is_some() {
            return view;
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
            Self::View(axis, inset) => {
                out.push_str("view(");
                if *axis != TimelineAxis::Block {
                    out.push_str(axis.as_str());
                }
                if *inset != ViewInset::AUTO {
                    if *axis != TimelineAxis::Block {
                        out.push(' ');
                    }
                    inset.write(out);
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
