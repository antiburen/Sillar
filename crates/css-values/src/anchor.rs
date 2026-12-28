//! Posicionamiento por ancla (css-anchor-position-1): `anchor()`, `anchor-size()` y los valores de
//! `anchor-name` y `position-anchor`. La colocacion esta en `sillar-layout`.

use crate::calc::{LengthPercentage, Range, Unit, parse_lp_with, parse_numeric};
use crate::context::Ctx;
use crate::parser::Parser;
use crate::properties::LonghandId;
use crate::util::{lower, write_number};
use crate::values::{CssValue, Ident, keywords, write_joined};
use std::rc::Rc;

/// La propiedad que se lee admite `anchor-size()`.
pub(crate) const ALLOW_SIZE: u8 = 1;
/// La propiedad que se lee admite `anchor()`.
pub(crate) const ALLOW_SIDE: u8 = 2;

/// Que funciones de ancla admite `id` (ya fisica): `anchor()` los lados; `anchor-size()` ademas
/// los tamanos y los margenes.
pub(crate) fn allowed(id: LonghandId) -> u8 {
    use LonghandId as L;
    match id {
        L::top | L::right | L::bottom | L::left => ALLOW_SIDE | ALLOW_SIZE,
        L::margin_top | L::margin_right | L::margin_bottom | L::margin_left => ALLOW_SIZE,
        L::width | L::height | L::min_width | L::min_height | L::max_width | L::max_height => ALLOW_SIZE,
        _ => 0,
    }
}

/// El lado del ancla que nombra `anchor()`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum AnchorSide {
    Inside,
    Outside,
    Top,
    Left,
    Right,
    Bottom,
    Start,
    End,
    SelfStart,
    SelfEnd,
    Center,
    /// De principio a fin del ancla; `math`, escrito con una funcion matematica.
    Percent {
        value: f32,
        math: bool,
    },
}

const SIDES: [(&str, AnchorSide); 11] = [
    ("inside", AnchorSide::Inside),
    ("outside", AnchorSide::Outside),
    ("top", AnchorSide::Top),
    ("left", AnchorSide::Left),
    ("right", AnchorSide::Right),
    ("bottom", AnchorSide::Bottom),
    ("start", AnchorSide::Start),
    ("end", AnchorSide::End),
    ("self-start", AnchorSide::SelfStart),
    ("self-end", AnchorSide::SelfEnd),
    ("center", AnchorSide::Center),
];

keywords! {
    /// La medida del ancla que pide `anchor-size()`.
    AnchorDim { Width = "width", Height = "height", Block = "block", Inline = "inline",
        SelfBlock = "self-block", SelfInline = "self-inline" }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum AnchorKind {
    Side(AnchorSide),
    /// Sin medida escrita, la del eje de la propiedad.
    Size(Option<AnchorDim>),
}

/// Una funcion `anchor()` o `anchor-size()` dentro de un valor.
#[derive(Clone, PartialEq, Debug)]
pub struct AnchorFn {
    /// `None`: el ancla por defecto de la caja.
    pub name: Option<Ident>,
    pub kind: AnchorKind,
    pub fallback: Option<LengthPercentage>,
}

pub(crate) fn dashed(p: &mut Parser) -> Option<Ident> {
    p.attempt(|p| Ident::custom(p, &[]).filter(|i| i.0.starts_with("--")))
}

fn side(p: &mut Parser, cx: &Ctx) -> Option<AnchorSide> {
    p.attempt(|p| {
        if let Some(word) = p.peek_ident() {
            let word = lower(word);
            let found = SIDES.iter().find(|s| s.0 == &*word)?.1;
            p.next();
            return Some(found);
        }
        let n = parse_numeric(p, cx).filter(|n| n.unit == Unit::Percent)?;
        Some(AnchorSide::Percent { value: n.value()?, math: n.math })
    })
}

fn fallback(p: &mut Parser, cx: &Ctx) -> Option<LengthPercentage> {
    parse_lp_with(p, cx, Range::All, true, false)
}

/// Los argumentos de `anchor()` (`size` falso) o de `anchor-size()`.
pub(crate) fn parse_function(mut p: Parser, cx: &Ctx, size: bool) -> Option<AnchorFn> {
    let need = if size { ALLOW_SIZE } else { ALLOW_SIDE };
    if cx.anchors.get() & need == 0 {
        return None;
    }
    let (mut name, mut at, mut dim) = (None, None, None);
    loop {
        if name.is_none()
            && let Some(n) = dashed(&mut p)
        {
            name = Some(n);
        } else if size
            && dim.is_none()
            && let Some(d) = p.attempt(|p| AnchorDim::from_keyword(&lower(p.ident()?)))
        {
            dim = Some(d);
        } else if !size
            && at.is_none()
            && let Some(s) = side(&mut p, cx)
        {
            at = Some(s);
        } else {
            break;
        }
    }
    let kind = if size { AnchorKind::Size(dim) } else { AnchorKind::Side(at?) };
    let fallback = if p.at_end() {
        None
    } else {
        // En `anchor-size()` la primera parte puede faltar entera, y con ella su coma.
        let bare = size && name.is_none() && dim.is_none();
        if !bare && !p.comma() {
            return None;
        }
        Some(fallback(&mut p, cx)?)
    };
    p.finish()?;
    Some(AnchorFn { name, kind, fallback })
}

impl AnchorFn {
    pub(crate) fn write(&self, out: &mut String) {
        out.push_str(match self.kind {
            AnchorKind::Side(_) => "anchor(",
            AnchorKind::Size(_) => "anchor-size(",
        });
        let start = out.len();
        if let Some(n) = &self.name {
            n.write(out);
        }
        let space = |out: &mut String| {
            if out.len() > start {
                out.push(' ');
            }
        };
        match self.kind {
            AnchorKind::Side(s) => {
                space(out);
                match s {
                    AnchorSide::Percent { value, math } => {
                        if math {
                            out.push_str("calc(");
                        }
                        write_number(value, out);
                        out.push('%');
                        if math {
                            out.push(')');
                        }
                    }
                    s => out.push_str(SIDES.iter().find(|x| x.1 == s).map_or("", |x| x.0)),
                }
            }
            AnchorKind::Size(Some(d)) => {
                space(out);
                d.write(out);
            }
            AnchorKind::Size(None) => {}
        }
        if let Some(f) = &self.fallback {
            if out.len() > start {
                out.push_str(", ");
            }
            f.write(out);
        }
        out.push(')');
    }
}

/// `anchor-name`: vacio es `none`.
#[derive(Clone, PartialEq, Debug)]
pub struct AnchorNames(pub Rc<[Ident]>);

impl AnchorNames {
    pub fn none() -> Self {
        Self(Rc::from([]))
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.iter().any(|n| &*n.0 == name)
    }
}

impl CssValue for AnchorNames {
    fn parse(p: &mut Parser, _: &Ctx) -> Option<Self> {
        if p.keyword("none") {
            return Some(Self::none());
        }
        p.comma_list(dashed).map(|names| Self(names.into()))
    }

    fn write(&self, out: &mut String) {
        if self.0.is_empty() {
            out.push_str("none");
        } else {
            write_joined(&self.0, ", ", out);
        }
    }
}

/// `position-anchor`: cual es el ancla por defecto.
#[derive(Clone, PartialEq, Debug)]
pub enum PositionAnchor {
    /// `none` sin `position-area`; con ella, `auto`.
    Normal,
    None,
    /// El ancla implicita.
    Auto,
    Name(Ident),
}

impl CssValue for PositionAnchor {
    fn parse(p: &mut Parser, _: &Ctx) -> Option<Self> {
        for (word, v) in [("normal", Self::Normal), ("none", Self::None), ("auto", Self::Auto)] {
            if p.keyword(word) {
                return Some(v);
            }
        }
        dashed(p).map(Self::Name)
    }

    fn write(&self, out: &mut String) {
        match self {
            Self::Normal => out.push_str("normal"),
            Self::None => out.push_str("none"),
            Self::Auto => out.push_str("auto"),
            Self::Name(n) => n.write(out),
        }
    }
}

/// `position-visibility`: con que condiciones se oculta del todo una caja. Sin ninguna, `always`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PositionVisibility(pub u8);

impl PositionVisibility {
    /// Sus anclas requeridas se han encontrado.
    pub const ANCHOR_VALID: u8 = 1;
    /// El ancla por defecto esta a la vista.
    pub const ANCHOR_VISIBLE: u8 = 2;
    /// La caja cabe en su bloque contenedor.
    pub const NO_OVERFLOW: u8 = 4;
    const WORDS: [(&str, u8); 3] = [("anchor-valid", Self::ANCHOR_VALID), ("anchor-visible", Self::ANCHOR_VISIBLE), ("no-overflow", Self::NO_OVERFLOW)];

    pub fn has(self, flag: u8) -> bool {
        self.0 & flag != 0
    }
}

impl CssValue for PositionVisibility {
    fn parse(p: &mut Parser, _: &Ctx) -> Option<Self> {
        if p.keyword("always") {
            return Some(Self(0));
        }
        let mut all = 0;
        while let Some((_, flag)) = Self::WORDS.into_iter().find(|(word, flag)| all & flag == 0 && p.keyword(word)) {
            all |= flag;
        }
        (all != 0).then_some(Self(all))
    }

    fn write(&self, out: &mut String) {
        if self.0 == 0 {
            return out.push_str("always");
        }
        let words: Vec<&str> = Self::WORDS.iter().filter(|(_, f)| self.has(*f)).map(|(w, _)| *w).collect();
        out.push_str(&words.join(" "));
    }
}

/// A que eje se refiere una palabra de `position-area`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AreaAxis {
    X,
    Y,
    Block,
    Inline,
    /// `start`, `end`...: el eje lo da su sitio (primero el de bloque).
    Either,
    /// `center` y `span-all`: valen para cualquiera.
    Both,
}

/// Que pistas de su eje toma.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AreaSpan {
    Start,
    End,
    SpanStart,
    SpanEnd,
    Center,
    All,
}

/// Con que se mide el principio del eje.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AreaFlow {
    /// Lados fisicos: el principio es la izquierda o arriba.
    Physical,
    /// El modo de escritura del bloque contenedor.
    Container,
    /// El de la caja.
    Own,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct AreaKeyword {
    pub name: &'static str,
    pub axis: AreaAxis,
    pub span: AreaSpan,
    pub flow: AreaFlow,
}

/// Las cuatro palabras de una familia, en el orden principio, final y las dos que abarcan.
macro_rules! family {
    ($axis:ident $flow:ident $a:literal $b:literal $c:literal $d:literal) => {
        [
            AreaKeyword { name: $a, axis: AreaAxis::$axis, span: AreaSpan::Start, flow: AreaFlow::$flow },
            AreaKeyword { name: $b, axis: AreaAxis::$axis, span: AreaSpan::End, flow: AreaFlow::$flow },
            AreaKeyword { name: $c, axis: AreaAxis::$axis, span: AreaSpan::SpanStart, flow: AreaFlow::$flow },
            AreaKeyword { name: $d, axis: AreaAxis::$axis, span: AreaSpan::SpanEnd, flow: AreaFlow::$flow },
        ]
    };
}

const FAMILIES: [[AreaKeyword; 4]; 12] = [
    family!(X Physical "left" "right" "span-left" "span-right"),
    family!(X Container "x-start" "x-end" "span-x-start" "span-x-end"),
    family!(X Own "self-x-start" "self-x-end" "span-self-x-start" "span-self-x-end"),
    family!(Y Physical "top" "bottom" "span-top" "span-bottom"),
    family!(Y Container "y-start" "y-end" "span-y-start" "span-y-end"),
    family!(Y Own "self-y-start" "self-y-end" "span-self-y-start" "span-self-y-end"),
    family!(Block Container "block-start" "block-end" "span-block-start" "span-block-end"),
    family!(Block Own "self-block-start" "self-block-end" "span-self-block-start" "span-self-block-end"),
    family!(Inline Container "inline-start" "inline-end" "span-inline-start" "span-inline-end"),
    family!(Inline Own "self-inline-start" "self-inline-end" "span-self-inline-start" "span-self-inline-end"),
    family!(Either Container "start" "end" "span-start" "span-end"),
    family!(Either Own "self-start" "self-end" "span-self-start" "span-self-end"),
];

const CENTER: AreaKeyword = AreaKeyword { name: "center", axis: AreaAxis::Both, span: AreaSpan::Center, flow: AreaFlow::Physical };
const SPAN_ALL: AreaKeyword = AreaKeyword { name: "span-all", axis: AreaAxis::Both, span: AreaSpan::All, flow: AreaFlow::Physical };

fn area_keyword(name: &str) -> Option<AreaKeyword> {
    FAMILIES.iter().flatten().chain([&CENTER, &SPAN_ALL]).find(|k| k.name.eq_ignore_ascii_case(name)).copied()
}

/// La palabra de la familia de eje `axis` y origen `flow` que toma las pistas `span`.
pub(crate) fn area_of(axis: AreaAxis, flow: AreaFlow, span: AreaSpan) -> Option<AreaKeyword> {
    match span {
        AreaSpan::Center => Some(CENTER),
        AreaSpan::All => Some(SPAN_ALL),
        _ => FAMILIES.iter().flatten().find(|k| k.axis == axis && k.flow == flow && k.span == span).copied(),
    }
}

/// `position-area`: las dos palabras en su orden canonico, o `none`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PositionArea(pub Option<(AreaKeyword, AreaKeyword)>);

impl PositionArea {
    pub const NONE: Self = Self(None);

    /// Ordena dos palabras que pueden ir juntas.
    pub(crate) fn pair(a: AreaKeyword, b: AreaKeyword) -> Option<Self> {
        use AreaAxis as A;
        let own = |k: AreaKeyword| k.flow == AreaFlow::Own;
        let (a, b) = match (a.axis, b.axis) {
            (A::Both, A::Both) => (a, b),
            (A::Both, A::X | A::Block) => (b, a),
            (A::Both, A::Y | A::Inline | A::Either) => (a, b),
            (A::X | A::Block | A::Either, A::Both) => (a, b),
            (A::Y | A::Inline, A::Both) => (b, a),
            (A::X, A::Y) => (a, b),
            (A::Y, A::X) => (b, a),
            (A::Block, A::Inline) if own(a) == own(b) => (a, b),
            (A::Inline, A::Block) if own(a) == own(b) => (b, a),
            (A::Either, A::Either) if own(a) == own(b) => (a, b),
            _ => return None,
        };
        Some(Self(Some((a, b))))
    }

    /// El valor computado: las logicas que no necesitan su eje se escriben sin el, y las que
    /// solo lo tenian por su sitio lo dicen (css-anchor-position-1, computado de `position-area`).
    pub fn computed(self) -> Self {
        use AreaAxis as A;
        let Some((a, b)) = self.0 else { return self };
        let as_axis = |k: AreaKeyword, axis| area_of(axis, k.flow, k.span).unwrap_or(k);
        let pair = match (a.axis, b.axis) {
            (A::Block, A::Inline) => (as_axis(a, A::Either), as_axis(b, A::Either)),
            (A::Block, A::Both) if b.span == AreaSpan::Center => (as_axis(a, A::Either), b),
            (A::Both, A::Inline) if a.span == AreaSpan::Center => (a, as_axis(b, A::Either)),
            (A::Either, A::Both) if b.span == AreaSpan::All => (as_axis(a, A::Block), b),
            (A::Both, A::Either) if a.span == AreaSpan::All => (a, as_axis(b, A::Inline)),
            _ => (a, b),
        };
        Self(Some(pair))
    }

    pub(crate) fn parse_keywords(p: &mut Parser) -> Option<Self> {
        let word = |p: &mut Parser| p.attempt(|p| area_keyword(p.ident()?));
        let a = word(p)?;
        match word(p) {
            Some(b) => Self::pair(a, b),
            None => match a.axis {
                AreaAxis::Both | AreaAxis::Either => Some(Self(Some((a, a)))),
                _ => Self::pair(a, SPAN_ALL),
            },
        }
    }
}

impl CssValue for PositionArea {
    fn parse(p: &mut Parser, _: &Ctx) -> Option<Self> {
        if p.keyword("none") {
            return Some(Self::NONE);
        }
        Self::parse_keywords(p)
    }

    fn write(&self, out: &mut String) {
        let Some((a, b)) = self.0 else { return out.push_str("none") };
        // `span-all` se calla junto a una palabra que ya dice de que eje es.
        let named = |k: AreaKeyword| !matches!(k.axis, AreaAxis::Both | AreaAxis::Either);
        if a == b || (b == SPAN_ALL && named(a)) {
            out.push_str(a.name);
        } else if a == SPAN_ALL && named(b) {
            out.push_str(b.name);
        } else {
            out.push_str(a.name);
            out.push(' ');
            out.push_str(b.name);
        }
    }
}
