//! `shape-outside`, `shape-margin` y `shape-image-threshold` (CSS Shapes 1).

use crate::calc::{LengthPercentage, Range, parse_lp, parse_number_or_percent};
use crate::context::Ctx;
use crate::motion::{rect_like, write_shape};
use crate::parser::Parser;
use crate::util::{lower, write_number};
use crate::values::{BasicShape, CssValue, Image, keywords, mix};
use std::rc::Rc;

keywords! {
    /// La caja de referencia de una forma; la de margen es la inicial.
    ShapeBox { Margin = "margin-box", Border = "border-box", Padding = "padding-box",
        Content = "content-box" }
}

/// `shape-outside`.
#[derive(Clone, PartialEq, Debug)]
pub enum ShapeOutside {
    None,
    /// Solo una caja, con las esquinas de `border-radius`.
    Box(ShapeBox),
    /// Una forma sobre una caja; `positioned`: se escribio `at` (o la forma no lo admite).
    Shape {
        shape: Rc<BasicShape>,
        positioned: bool,
        reference: ShapeBox,
    },
    /// Los pixeles cuyo alfa pasa de `shape-image-threshold`.
    Image(Image),
}

fn basic(p: &mut Parser, cx: &Ctx) -> Option<(BasicShape, bool)> {
    p.attempt(|p| {
        let (name, mut f) = p.any_function()?;
        let name = lower(name);
        let f = &mut f;
        let shape = match &*name {
            "rect" | "xywh" => (rect_like(&name, f, cx)?, true),
            _ => BasicShape::parse_function(&name, f, cx)?,
        };
        f.finish()?;
        Some(shape)
    })
}

impl CssValue for ShapeOutside {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        if p.keyword("none") {
            return Some(Self::None);
        }
        if let Some(image) = Image::parse_some(p, cx) {
            return Some(Self::Image(image));
        }
        let before = p.attempt(|p| ShapeBox::parse(p, cx));
        let Some((shape, positioned)) = basic(p, cx) else { return before.map(Self::Box) };
        let reference = before.or_else(|| p.attempt(|p| ShapeBox::parse(p, cx))).unwrap_or(ShapeBox::Margin);
        Some(Self::Shape { shape: shape.into(), positioned, reference })
    }

    fn write(&self, out: &mut String) {
        match self {
            Self::None => out.push_str("none"),
            Self::Box(b) => b.write(out),
            Self::Image(i) => i.write(out),
            Self::Shape { shape, positioned, reference } => {
                write_shape(shape, *positioned, out);
                if *reference != ShapeBox::Margin {
                    out.push(' ');
                    reference.write(out);
                }
            }
        }
    }

    fn lerp(&self, o: &Self, t: f32) -> Option<Self> {
        self.combine(o, &|a, b| a.lerp(b, t))
    }

    fn add(&self, over: &Self) -> Option<Self> {
        self.combine(over, &|a, b| a.add(b))
    }
}

impl ShapeOutside {
    /// Dos formas de la misma clase sobre la misma caja; lo demas cambia de golpe.
    fn combine(&self, o: &Self, f: &dyn Fn(&LengthPercentage, &LengthPercentage) -> Option<LengthPercentage>) -> Option<Self> {
        let (Self::Shape { shape: a, positioned: p, reference: r }, Self::Shape { shape: b, positioned: q, reference: s }) = (self, o) else {
            return None;
        };
        (r == s).then_some(())?;
        Some(Self::Shape { shape: a.combine(b, f)?.into(), positioned: *p || *q, reference: *r })
    }

    /// La imagen de la que sale la forma.
    pub fn image(&self) -> Option<&Image> {
        match self {
            Self::Image(i) => Some(i),
            _ => None,
        }
    }
}

/// `shape-margin`: una longitud o porcentaje que no baja de cero.
#[derive(Clone, PartialEq, Debug)]
pub struct ShapeMargin(pub LengthPercentage);

impl ShapeMargin {
    fn clamped(l: LengthPercentage) -> Self {
        Self(match l {
            LengthPercentage::Px(v) => LengthPercentage::Px(v.max(0.0)),
            LengthPercentage::Percent(v) => LengthPercentage::Percent(v.max(0.0)),
            calc => calc,
        })
    }
}

impl CssValue for ShapeMargin {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        parse_lp(p, cx, Range::NonNegative).map(Self)
    }
    fn write(&self, out: &mut String) {
        self.0.write(out);
    }
    fn lerp(&self, o: &Self, t: f32) -> Option<Self> {
        self.0.lerp(&o.0, t).map(Self::clamped)
    }
    fn add(&self, o: &Self) -> Option<Self> {
        self.0.add(&o.0).map(Self::clamped)
    }
}

/// `shape-image-threshold`: un alfa de 0 a 1.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ShapeThreshold(pub f32);

impl CssValue for ShapeThreshold {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        parse_number_or_percent(p, cx, Range::All).map(|v| Self(v.clamp(0.0, 1.0)))
    }
    fn write(&self, out: &mut String) {
        write_number(self.0, out);
    }
    fn lerp(&self, o: &Self, t: f32) -> Option<Self> {
        Some(Self(mix(self.0, o.0, t).clamp(0.0, 1.0)))
    }
    fn add(&self, o: &Self) -> Option<Self> {
        Some(Self((self.0 + o.0).clamp(0.0, 1.0)))
    }
}
