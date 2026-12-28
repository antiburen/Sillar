//! `corner-shape` (css-borders-4, 3.7 a 3.9): el valor de una esquina y las abreviaturas que lo
//! llevan, solo o junto a su radio.

use crate::calc::{LengthPercentage, Range, parse_lp, parse_number};
use crate::color::Specified;
use crate::context::Ctx;
use crate::parser::Parser;
use crate::properties::{ComputedStyle, LonghandId, PropertyValue};
use crate::util::write_number;
use crate::values::{CssValue, Pair, parse_radii, write_radii};
use crate::written::box_index;
use PropertyValue as V;

/// Las palabras y su parametro.
const KEYWORDS: [(&str, f32); 6] =
    [("round", 1.0), ("squircle", 2.0), ("square", f32::INFINITY), ("bevel", 0.0), ("scoop", -1.0), ("notch", f32::NEG_INFINITY)];

/// `<corner-shape-value>`: el parametro de la superelipse y si se escribio con una palabra, que
/// solo cuenta para el valor declarado (el calculado es `superellipse()`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CornerShape {
    pub k: f32,
    keyword: bool,
}

impl CornerShape {
    /// El valor inicial calculado.
    pub const ROUND: Self = Self { k: 1.0, keyword: false };

    #[doc(hidden)] // interno de sillar-css
    pub fn computed(self) -> Self {
        Self { keyword: false, ..self }
    }
}

impl CssValue for CornerShape {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        if let Some(k) = p.attempt(|p| {
            let word = p.ident()?;
            KEYWORDS.iter().find(|k| word.eq_ignore_ascii_case(k.0)).map(|k| k.1)
        }) {
            return Some(Self { k, keyword: true });
        }
        p.attempt(|p| {
            let mut f = p.function("superellipse")?;
            let k = if f.keyword("infinity") {
                f32::INFINITY
            } else if f.keyword("-infinity") {
                f32::NEG_INFINITY
            } else {
                parse_number(&mut f, cx, Range::All)?
            };
            f.finish()?;
            Some(Self { k: if k.is_nan() { 0.0 } else { k }, keyword: false })
        })
    }

    fn write(&self, out: &mut String) {
        if self.keyword
            && Specified::is_on()
            && let Some((word, _)) = KEYWORDS.iter().find(|k| k.1 == self.k)
        {
            out.push_str(word);
            return;
        }
        out.push_str("superellipse(");
        write_number(self.k, out);
        out.push(')');
    }

    fn lerp(&self, o: &Self, t: f32) -> Option<Self> {
        Some(Self { k: sillar_corners::interpolate(self.k, o.k, t), keyword: false })
    }
}

impl ComputedStyle {
    /// El parametro de cada esquina: superior izquierda, superior derecha, inferior derecha e
    /// inferior izquierda.
    pub fn corner_shapes(&self) -> [f32; 4] {
        let s = &self.rare_box;
        [s.corner_top_left_shape.k, s.corner_top_right_shape.k, s.corner_bottom_right_shape.k, s.corner_bottom_left_shape.k]
    }
}

/// Las longhands de forma de una abreviatura `ids` y las de radio: van primero las de forma y, si
/// las hay, otras tantas de radio.
fn split(ids: &[LonghandId]) -> (&[LonghandId], &[LonghandId]) {
    let is_shape = |id: &LonghandId| {
        let v = crate::shorthand::initial(*id);
        matches!(v, V::corner_top_left_shape(_) | V::corner_top_right_shape(_) | V::corner_bottom_right_shape(_) | V::corner_bottom_left_shape(_))
    };
    let n = ids.iter().take_while(|id| is_shape(id)).count();
    ids.split_at(n)
}

/// De uno a `n` valores leidos con `one`.
fn up_to<T: Clone>(n: usize, p: &mut Parser, mut one: impl FnMut(&mut Parser) -> Option<T>) -> Option<Vec<T>> {
    let mut v = Vec::with_capacity(n);
    while v.len() < n
        && let Some(x) = one(p)
    {
        v.push(x);
    }
    (!v.is_empty()).then(|| (0..n).map(|i| v[box_index(i, v.len())].clone()).collect())
}

/// Los radios de las `n` esquinas de una abreviatura.
fn radii(n: usize, p: &mut Parser, cx: &Ctx) -> Option<Vec<Pair>> {
    let lp = |p: &mut Parser| parse_lp(p, cx, Range::NonNegative);
    p.attempt(|p| match n {
        4 => parse_radii(p, cx).map(Vec::from),
        // El de una esquina: `x y` o `x / y`.
        1 => {
            let x = lp(p)?;
            let y = if p.delim('/') { lp(p)? } else { lp(p).unwrap_or_else(|| x.clone()) };
            Some(vec![Pair { x, y }])
        }
        // Las dos de un lado: `h{1,2} [/ v{1,2}]`.
        _ => {
            let x = up_to(2, p, lp)?;
            let y = if p.delim('/') { up_to(2, p, lp)? } else { x.clone() };
            Some(x.into_iter().zip(y).map(|(x, y)| Pair { x, y }).collect())
        }
    })
}

/// Lee una abreviatura `corner*` de longhands `ids`: las formas, los radios o las dos cosas, en
/// cualquier orden. Lo que falta toma su valor inicial.
pub(crate) fn parse(ids: &[LonghandId], p: &mut Parser, cx: &Ctx) -> Option<Vec<(LonghandId, PropertyValue)>> {
    let (shapes, sizes) = split(ids);
    let (mut shape, mut size) = (None, None);
    loop {
        if shape.is_none()
            && let Some(v) = up_to(shapes.len(), p, |p| CornerShape::parse(p, cx))
        {
            shape = Some(v);
        } else if size.is_none()
            && !sizes.is_empty()
            && let Some(v) = radii(sizes.len(), p, cx)
        {
            size = Some(v);
        } else {
            break;
        }
    }
    if shape.is_none() && size.is_none() {
        return None;
    }
    let shape = shape.unwrap_or_else(|| vec![CornerShape { keyword: true, ..CornerShape::ROUND }; shapes.len()]);
    let size = size.unwrap_or_else(|| vec![Pair::ZERO; sizes.len()]);
    // Las logicas llevan la variante de su fisica de referencia; la cascada la mueve.
    let shaped = shapes.iter().zip(shape).map(|(id, v)| (*id, V::corner_top_left_shape(v)));
    Some(shaped.chain(sizes.iter().zip(size).map(|(id, v)| (*id, V::border_top_left_radius(v)))).collect())
}

/// La forma mas corta de cuatro valores (o dos) con la regla de las cajas.
fn shortest(v: &[String]) -> String {
    let n = match v {
        [a, b, c, d] if d == b && c == a && b == a => 1,
        [a, b, c, d] if d == b && c == a => 2,
        [_, b, _, d] if d == b => 3,
        [a, b] if a == b => 1,
        _ => v.len(),
    };
    v[..n].join(" ")
}

fn write_sides(radii: &[Pair]) -> String {
    let mut out = String::new();
    match radii {
        [a] => a.write(&mut out),
        [a, b] => {
            let write = |v: [&LengthPercentage; 2], out: &mut String| {
                v[0].write(out);
                if v[0] != v[1] {
                    out.push(' ');
                    v[1].write(out);
                }
            };
            write([&a.x, &b.x], &mut out);
            if a.x != a.y || b.x != b.y {
                out.push_str(" / ");
                write([&a.y, &b.y], &mut out);
            }
        }
        _ => {
            if let Ok(four) = <&[Pair; 4]>::try_from(radii) {
                write_radii(four, &mut out);
            }
        }
    }
    out
}

/// Escribe una abreviatura `corner*` con los valores de sus longhands: lo inicial se omite.
pub(crate) fn serialize(values: &[PropertyValue]) -> Option<String> {
    let (mut shapes, mut sizes) = (Vec::new(), Vec::new());
    for v in values {
        match v {
            V::corner_top_left_shape(s) | V::corner_top_right_shape(s) | V::corner_bottom_right_shape(s) | V::corner_bottom_left_shape(s) => shapes.push(*s),
            V::border_top_left_radius(r) | V::border_top_right_radius(r) | V::border_bottom_right_radius(r) | V::border_bottom_left_radius(r) => {
                sizes.push(r.clone())
            }
            _ => return None,
        }
    }
    let shape = shortest(&shapes.iter().map(CssValue::to_css).collect::<Vec<_>>());
    if sizes.is_empty() {
        return Some(shape);
    }
    let round = shapes.iter().all(|s| s.k == CornerShape::ROUND.k);
    let flat = sizes.iter().all(|r| *r == Pair::ZERO);
    Some(match (round, flat) {
        (true, _) => write_sides(&sizes),
        (false, true) => shape,
        (false, false) => format!("{shape} {}", write_sides(&sizes)),
    })
}
