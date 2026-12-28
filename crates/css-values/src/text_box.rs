//! `text-box-trim` y `text-box-edge` (css-inline-3).

use crate::context::Ctx;
use crate::parser::Parser;
use crate::util::lower;
use crate::values::{CssValue, keywords};

keywords! {
    TextBoxTrim { None = "none", TrimStart = "trim-start", TrimEnd = "trim-end",
        TrimBoth = "trim-both" }
    OverEdge { Text = "text", Ideographic = "ideographic", IdeographicInk = "ideographic-ink",
        Cap = "cap", Ex = "ex" }
    UnderEdge { Text = "text", Ideographic = "ideographic", IdeographicInk = "ideographic-ink",
        Alphabetic = "alphabetic" }
}

impl TextBoxTrim {
    pub fn start(self) -> bool {
        matches!(self, Self::TrimStart | Self::TrimBoth)
    }
    pub fn end(self) -> bool {
        matches!(self, Self::TrimEnd | Self::TrimBoth)
    }
}

/// `auto | <text-edge>`: la metrica de arriba y la de abajo; `None` es `auto`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TextBoxEdge(pub Option<(OverEdge, UnderEdge)>);

impl CssValue for TextBoxEdge {
    fn parse(p: &mut Parser, _: &Ctx) -> Option<Self> {
        if p.keyword("auto") {
            return Some(Self(None));
        }
        let first = lower(p.ident()?).into_owned();
        // Con una sola: las dos con esa palabra si las dos la admiten, y `text` la que falte.
        let second = p.attempt(|p| UnderEdge::from_keyword(&lower(p.ident()?)));
        let over = OverEdge::from_keyword(&first);
        let edges = match (over, second) {
            (Some(over), Some(under)) => (over, under),
            (Some(over), None) => (over, UnderEdge::from_keyword(&first).unwrap_or(UnderEdge::Text)),
            (None, None) => (OverEdge::Text, UnderEdge::from_keyword(&first)?),
            (None, Some(_)) => return None,
        };
        Some(Self(Some(edges)))
    }

    fn write(&self, out: &mut String) {
        let Some((over, under)) = self.0 else { return out.push_str("auto") };
        match (over, under) {
            // La forma mas corta que se lee igual.
            (OverEdge::Text, UnderEdge::Alphabetic) => out.push_str(under.as_str()),
            (OverEdge::Cap | OverEdge::Ex, UnderEdge::Text) => out.push_str(over.as_str()),
            _ if over.as_str() == under.as_str() => out.push_str(over.as_str()),
            _ => {
                out.push_str(over.as_str());
                out.push(' ');
                out.push_str(under.as_str());
            }
        }
    }
}
