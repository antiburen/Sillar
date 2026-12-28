//! `calc-size()` e `interpolate-size` (css-sizing-4): cuentas con un tamano de palabra clave, y
//! su interpolacion.

use crate::anchor::AnchorFn;
use crate::calc::{LengthPercentage, parse_size_sum};
use crate::context::Ctx;
use crate::parser::Parser;
use crate::properties::PropertyValue;
use crate::token::Token;
use crate::util::lower;
use crate::values::{CssValue, Size, keywords};
use std::rc::Rc;

keywords! {
    InterpolateSize { NumericOnly = "numeric-only", AllowKeywords = "allow-keywords" }
}

/// `calc-size()` anidados que se admiten.
const MAX_NESTED: usize = 32;

/// Sobre que tamano se calcula.
#[derive(Clone, PartialEq, Debug)]
pub enum Basis {
    Auto,
    MinContent,
    MaxContent,
    FitContent,
    Stretch,
    /// Solo en `flex-basis`.
    Content,
    Any,
    Length(LengthPercentage),
    Nested(Rc<CalcSize>),
}

/// `calc-size(<base>, <cuenta>)`; la cuenta puede usar `size`, el tamano de la base.
#[derive(Clone, PartialEq, Debug)]
pub struct CalcSize {
    pub basis: Basis,
    pub calc: LengthPercentage,
}

/// Lo que admite la propiedad que lo lee.
#[derive(Clone, Copy)]
pub(crate) struct Allowed {
    /// `auto` como base (no en `max-width` ni `max-height`).
    pub auto: bool,
    /// `content` (solo `flex-basis`).
    pub content: bool,
}

impl CalcSize {
    /// La base de dentro del todo, sin `calc-size()` anidados.
    pub fn basis(&self) -> &Basis {
        match &self.basis {
            Basis::Nested(inner) => inner.basis(),
            basis => basis,
        }
    }

    /// El tamano de palabra clave como el que se comporta, si es uno.
    pub fn keyword(&self) -> Option<Size> {
        Some(match self.basis() {
            Basis::Auto => Size::Auto,
            Basis::MinContent => Size::MinContent,
            Basis::MaxContent => Size::MaxContent,
            Basis::FitContent => Size::FitContent,
            Basis::Stretch => Size::Stretch,
            Basis::Content => Size::Content,
            Basis::Any | Basis::Length(_) | Basis::Nested(_) => return None,
        })
    }

    /// Lo que mide si `size` es lo que mide su base de palabra clave; los porcentajes de la
    /// cuenta van contra `base`.
    pub fn apply(&self, size: f32, base: f32) -> f32 {
        let size = match &self.basis {
            Basis::Nested(inner) => inner.apply(size, base),
            _ => size,
        };
        rounded(self.calc.resolve_with_size(base, size))
    }

    /// Tamano definido, si no depende de una palabra clave; `base` es `None` cuando la referencia
    /// es indefinida.
    pub fn resolve(&self, base: Option<f32>) -> Option<f32> {
        let size = match &self.basis {
            Basis::Any => 0.0,
            Basis::Length(l) if !l.has_percent() || base.is_some() => l.resolve_non_negative(base.unwrap_or(0.0)),
            Basis::Nested(inner) => inner.resolve(base)?,
            _ => return None,
        };
        // Un porcentaje de la cuenta sin referencia vale 0.
        Some(rounded(self.calc.resolve_with_size(base.unwrap_or(0.0), size)).max(0.0))
    }

    /// Sin anidar y con una base de palabra clave, `any` o `100%`, lista para interpolar.
    fn prepared(&self) -> Option<(Basis, LengthPercentage)> {
        let (basis, inner) = match &self.basis {
            Basis::Nested(inner) => {
                let (basis, calc) = inner.prepared()?;
                (basis, Some(calc))
            }
            Basis::Length(l) if !l.has_percent() => (Basis::Any, Some(l.clone())),
            Basis::Length(l) => (Basis::Length(LengthPercentage::Percent(100.0)), Some(l.percent_as_size()?).filter(|c| !c.is_size())),
            basis => (basis.clone(), None),
        };
        let calc = match inner {
            Some(inner) => self.calc.with_size(&inner)?,
            None => self.calc.clone(),
        };
        Some((basis, calc))
    }

    /// Como `calc-size()` para interpolar cualquier tamano; `None` si no se puede.
    fn of(size: &Size) -> Option<(Basis, LengthPercentage)> {
        let basis = match size {
            Size::Calc(c) => return c.prepared(),
            Size::Length(l) => return Some((Basis::Any, l.clone())),
            Size::Auto => Basis::Auto,
            Size::MinContent => Basis::MinContent,
            Size::MaxContent => Basis::MaxContent,
            Size::FitContent => Basis::FitContent,
            Size::Stretch => Basis::Stretch,
            Size::Content => Basis::Content,
            Size::None | Size::FitContentLimit(_) => return None,
        };
        Some((basis, LengthPercentage::size()))
    }

    /// El intermedio entre dos tamanos cuando alguno es `calc-size()`.
    pub(crate) fn lerp(a: &Size, b: &Size, t: f32) -> Option<Size> {
        let ((from, x), (to, y)) = (Self::of(a)?, Self::of(b)?);
        let basis = Self::common(from, to)?;
        Some(Size::Calc(Rc::new(Self { basis, calc: x.lerp(&y, t)? })))
    }

    /// La suma de dos tamanos (composicion de animaciones) cuando alguno es `calc-size()`.
    pub(crate) fn add(a: &Size, b: &Size) -> Option<Size> {
        let ((from, x), (to, y)) = (Self::of(a)?, Self::of(b)?);
        let basis = Self::common(from, to)?;
        Some(Size::Calc(Rc::new(Self { basis, calc: x.add(&y)? })))
    }

    fn common(a: Basis, b: Basis) -> Option<Basis> {
        match (a, b) {
            (a, b) if a == b => Some(a),
            (Basis::Any, b) => Some(b),
            (a, Basis::Any) => Some(a),
            _ => None,
        }
    }

    pub(crate) fn write(&self, out: &mut String) {
        out.push_str("calc-size(");
        match &self.basis {
            Basis::Auto => out.push_str("auto"),
            Basis::MinContent => out.push_str("min-content"),
            Basis::MaxContent => out.push_str("max-content"),
            Basis::FitContent => out.push_str("fit-content"),
            Basis::Stretch => out.push_str("stretch"),
            Basis::Content => out.push_str("content"),
            Basis::Any => out.push_str("any"),
            Basis::Length(l) => l.write(out),
            Basis::Nested(inner) => inner.write(out),
        }
        out.push_str(", ");
        self.calc.write_bare(out);
        out.push(')');
    }

    /// Lee `calc-size(...)`, con su nombre.
    pub(crate) fn parse(p: &mut Parser, cx: &Ctx, allowed: Allowed) -> Option<Self> {
        p.attempt(|p| match p.next()? {
            Token::Function(name) if name.eq_ignore_ascii_case("calc-size") => Self::arguments(&mut p.nested(), cx, allowed, 0),
            _ => None,
        })
    }

    fn arguments(p: &mut Parser, cx: &Ctx, allowed: Allowed, depth: usize) -> Option<Self> {
        let keyword = p.attempt(|p| {
            Some(match &*lower(p.ident()?) {
                "auto" if allowed.auto => Basis::Auto,
                "content" if allowed.content => Basis::Content,
                "min-content" => Basis::MinContent,
                "max-content" => Basis::MaxContent,
                "fit-content" => Basis::FitContent,
                "stretch" => Basis::Stretch,
                "any" => Basis::Any,
                _ => return None,
            })
        });
        let basis = match keyword {
            Some(basis) => basis,
            None => match p.attempt(|p| match p.next()? {
                Token::Function(name) if name.eq_ignore_ascii_case("calc-size") && depth < MAX_NESTED => {
                    Self::arguments(&mut p.nested(), cx, allowed, depth + 1)
                }
                _ => None,
            }) {
                Some(inner) => Basis::Nested(inner.into()),
                None => Basis::Length(parse_size_sum(p, cx, false)?),
            },
        };
        if !p.comma() {
            return None;
        }
        // Con `any` no hay tamano que usar.
        let calc = parse_size_sum(p, cx, basis != Basis::Any)?;
        p.finish()?;
        Some(Self { basis, calc })
    }
}

/// `anchor-size()` en un tamano, tambien dentro de su `calc-size()`.
impl Size {
    pub fn has_anchor(&self) -> bool {
        match self {
            Self::Length(l) => l.has_anchor(),
            Self::Calc(c) => c.has_anchor(),
            _ => false,
        }
    }

    /// Como [`LengthPercentage::resolve_anchors`].
    pub fn resolve_anchors(&self, f: &mut dyn FnMut(&AnchorFn) -> Option<f32>) -> Option<Self> {
        self.map_lengths(&mut |l| l.resolve_anchors(f))
    }

    pub fn rewrite_anchors(&self, f: &dyn Fn(&mut AnchorFn)) -> Self {
        self.map_lengths(&mut |l| Some(l.rewrite_anchors(f))).unwrap_or_else(|| self.clone())
    }

    fn map_lengths(&self, f: &mut dyn FnMut(&LengthPercentage) -> Option<LengthPercentage>) -> Option<Self> {
        Some(match self {
            Self::Length(l) => Self::Length(f(l)?),
            Self::Calc(c) => Self::Calc(c.map_lengths(f)?.into()),
            other => other.clone(),
        })
    }
}

impl CalcSize {
    // La profundidad de los anidados la acota `MAX_NESTED` al leerlos.
    fn has_anchor(&self) -> bool {
        self.calc.has_anchor()
            || match &self.basis {
                Basis::Length(l) => l.has_anchor(),
                Basis::Nested(inner) => inner.has_anchor(),
                _ => false,
            }
    }

    fn map_lengths(&self, f: &mut dyn FnMut(&LengthPercentage) -> Option<LengthPercentage>) -> Option<Self> {
        let basis = match &self.basis {
            Basis::Length(l) => Basis::Length(f(l)?),
            Basis::Nested(inner) => Basis::Nested(inner.map_lengths(f)?.into()),
            basis => basis.clone(),
        };
        Some(Self { basis, calc: f(&self.calc)? })
    }
}

/// Las cajas se truncan a 1/64 y la cuenta en coma flotante se queda corta.
fn rounded(v: f32) -> f32 {
    (v * 1024.0).round() / 1024.0
}

/// Entre un tamano de palabra clave y una longitud, con `interpolate-size: allow-keywords`, la
/// palabra pasa a ser `calc-size(<palabra>, size)`.
pub fn allow_keyword_sizes(from: &mut PropertyValue, to: &mut PropertyValue) {
    use PropertyValue as V;
    let (a, b) = match (from, to) {
        (V::width(a), V::width(b)) | (V::height(a), V::height(b)) | (V::min_width(a), V::min_width(b)) => (a, b),
        (V::min_height(a), V::min_height(b)) | (V::max_width(a), V::max_width(b)) | (V::max_height(a), V::max_height(b)) => (a, b),
        (V::flex_basis(a), V::flex_basis(b)) => (a, b),
        _ => return,
    };
    let keyword = |s: &Size| matches!(s, Size::Auto | Size::MinContent | Size::MaxContent | Size::FitContent | Size::Stretch | Size::Content);
    let (word, other) = if keyword(a) { (a, b) } else { (b, a) };
    if keyword(word)
        && matches!(other, Size::Length(_))
        && let Some((basis, calc)) = CalcSize::of(word)
    {
        *word = Size::Calc(Rc::new(CalcSize { basis, calc }));
    }
}
