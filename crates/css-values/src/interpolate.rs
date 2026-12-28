//! Interpolacion y composicion que no salen de leer un valor: las listas, los tipos con palabras
//! clave que valen un numero y lo que solo es discreto entre ciertos valores (Web Animations 1,
//! "animation of specific properties").

use crate::color::Color;
use crate::context::Ctx;
use crate::parser::Parser;
use crate::properties::PropertyValue;
use crate::values::{
    AutoLength, Clip, CssValue, FilterOp, FontSetting, FontStyle, List, Shadow, Spacing, TabSize, TextSizeAdjust, TrackBreadth, TrackItem, TrackSize, mix,
    write_joined,
};

/// Tope de una lista a la que se le van sumando otras, y de la que sale de repetir dos.
const MAX_APPENDED: usize = 1024;

impl<T: CssValue> CssValue for List<T> {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        if let Some(k) = T::EMPTY
            && p.keyword(k)
        {
            return Some(Self::empty());
        }
        if T::SEPARATOR == " " {
            let mut v = vec![T::parse(p, cx)?];
            while !p.at_end() {
                v.push(T::parse(p, cx)?);
            }
            return Some(v.into());
        }
        p.comma_list(|p| T::parse(p, cx)).map(Into::into)
    }

    fn write(&self, out: &mut String) {
        if self.is_empty() {
            return out.push_str(T::EMPTY.unwrap_or("none"));
        }
        write_joined(self, T::SEPARATOR, out);
    }

    fn lerp(&self, other: &Self, t: f32) -> Option<Self> {
        // En las de filtros y sombras, a la mas corta (o `none`) se le completan las que faltan
        // con la que no hace nada.
        if T::APPENDS {
            let at = |a: &Self, b: &Self, i: usize| a.get(i).cloned().or_else(|| b[i].neutral());
            let v: Option<Vec<T>> = (0..self.len().max(other.len())).map(|i| at(self, other, i)?.lerp(&at(other, self, i)?, t)).collect();
            return v.map(Into::into);
        }
        // Dos elementos iguales se quedan como estan, se interpolen o no (`contain`).
        pairs(self, other)?.map(|(a, b)| if a == b { Some(a.clone()) } else { a.lerp(b, t) }).collect::<Option<Vec<T>>>().map(Into::into)
    }

    fn add(&self, over: &Self) -> Option<Self> {
        if T::APPENDS {
            return (self.len() + over.len() <= MAX_APPENDED).then(|| self.iter().chain(over.iter()).cloned().collect::<Vec<_>>().into());
        }
        pairs(self, over)?.map(|(a, b)| a.add(b)).collect::<Option<Vec<T>>>().map(Into::into)
    }

    fn accumulate(&self, over: &Self) -> Option<Self> {
        if T::APPENDS {
            let at = |a: &Self, b: &Self, i: usize| a.get(i).cloned().or_else(|| b[i].neutral());
            let v: Option<Vec<T>> = (0..self.len().max(over.len())).map(|i| at(self, over, i)?.accumulate(&at(over, self, i)?)).collect();
            return v.map(Into::into);
        }
        pairs(self, over)?.map(|(a, b)| a.accumulate(b)).collect::<Option<Vec<T>>>().map(Into::into)
    }
}

/// Que elemento va con cual en dos listas que no se completan: los de igual posicion y, en las
/// que se repiten, hasta el minimo comun multiplo de sus largos.
fn pairs<'a, T: CssValue>(a: &'a List<T>, b: &'a List<T>) -> Option<impl Iterator<Item = (&'a T, &'a T)>> {
    let len = if a.len() == b.len() {
        a.len()
    } else if T::REPEATS && !a.is_empty() && !b.is_empty() {
        let (mut x, mut y) = (a.len(), b.len());
        while y != 0 {
            (x, y) = (y, x % y);
        }
        (a.len() / x).checked_mul(b.len()).filter(|n| *n <= MAX_APPENDED)?
    } else {
        return None;
    };
    Some((0..len).map(move |i| (&a[i % a.len()], &b[i % b.len()])))
}

/// Pares de valores que ni se interpolan ni se componen aunque su tipo si sepa: `normal` en los
/// huecos (CSS Box Alignment 3, 8.1) y `font-feature-settings` (CSS Fonts 4, 6.12).
pub(crate) fn discrete(a: &PropertyValue, b: &PropertyValue) -> bool {
    use PropertyValue as V;
    match (a, b) {
        (V::row_gap(a), V::row_gap(b)) | (V::column_gap(a), V::column_gap(b)) => *a == Spacing::Normal || *b == Spacing::Normal,
        (V::font_feature_settings(_), _) => true,
        _ => false,
    }
}

pub(crate) fn tab_size(a: &TabSize, b: &TabSize, t: f32) -> Option<TabSize> {
    match (a, b) {
        (TabSize::Spaces(a), TabSize::Spaces(b)) => Some(TabSize::Spaces(mix(*a, *b, t))),
        (TabSize::Length(a), TabSize::Length(b)) => Some(TabSize::Length(mix(*a, *b, t))),
        _ => None,
    }
}

/// `normal` es `oblique 0deg`; `italic` no tiene angulo (CSS Fonts 4, 2.4).
fn slant(s: FontStyle) -> Option<f32> {
    match s {
        FontStyle::Normal => Some(0.0),
        FontStyle::Oblique(a) => Some(a),
        FontStyle::Italic => None,
    }
}

pub(crate) fn oblique(angle: f32) -> FontStyle {
    if angle == 0.0 { FontStyle::Normal } else { FontStyle::Oblique(angle.clamp(-90.0, 90.0)) }
}

pub(crate) fn font_style(a: FontStyle, b: FontStyle, t: f32) -> Option<FontStyle> {
    Some(oblique(mix(slant(a)?, slant(b)?, t)))
}

pub(crate) fn font_style_add(a: FontStyle, b: FontStyle) -> Option<FontStyle> {
    Some(oblique(slant(a)? + slant(b)?))
}

/// Dos ajustes de la misma etiqueta (CSS Fonts 4, 6.13).
pub(crate) fn setting(a: &FontSetting, b: &FontSetting, value: impl Fn(f32, f32) -> f32) -> Option<FontSetting> {
    (a.tag == b.tag).then(|| FontSetting { tag: a.tag, value: value(a.value, b.value) })
}

pub(crate) fn text_size_adjust(a: TextSizeAdjust, b: TextSizeAdjust, value: impl Fn(f32, f32) -> f32) -> Option<TextSizeAdjust> {
    match (a, b) {
        (TextSizeAdjust::Percent(a), TextSizeAdjust::Percent(b)) => Some(TextSizeAdjust::Percent(value(a, b))),
        _ => None,
    }
}

/// Lado a lado; `auto` solo va con `auto` (CSS Masking 1, 5.1).
pub(crate) fn clip(a: &Clip, b: &Clip, side: impl Fn(&AutoLength, &AutoLength) -> Option<AutoLength>) -> Option<Clip> {
    let (Clip::Rect(a), Clip::Rect(b)) = (a, b) else { return None };
    let one = |i: usize| if a[i] == AutoLength::Auto && b[i] == AutoLength::Auto { Some(AutoLength::Auto) } else { side(&a[i], &b[i]) };
    Some(Clip::Rect(Box::new([one(0)?, one(1)?, one(2)?, one(3)?])))
}

/// Los filtros con el color de sus sombras puesto por `color`: en el valor resuelto de `filter`
/// no queda `currentcolor`.
pub(crate) fn shadow_colors(list: &List<FilterOp>, color: impl Fn(&Color) -> Color) -> List<FilterOp> {
    let one = |f: &FilterOp| match f {
        FilterOp::DropShadow(s) => FilterOp::DropShadow(Shadow { color: color(&s.color), ..s.clone() }),
        other => other.clone(),
    };
    list.iter().map(one).collect::<Vec<_>>().into()
}

/// Las pistas de dos plantillas, cada una con su pareja; `None` si no tienen las mismas (CSS Grid
/// 2, 7.2.5). Los nombres de linea no cuentan para emparejar y son discretos: valen los de `names`.
fn zip_tracks(
    a: &[TrackItem],
    b: &[TrackItem],
    names: &[TrackItem],
    size: &impl Fn(&TrackSize, &TrackSize) -> TrackSize,
    depth: usize,
) -> Option<Vec<TrackItem>> {
    let tracks = |v: &'_ [TrackItem]| v.iter().filter(|i| !matches!(i, TrackItem::Names(_))).cloned().collect::<Vec<_>>();
    let (x, y) = (tracks(a), tracks(b));
    if x.len() != y.len() {
        return None;
    }
    let mut pairs = x.iter().zip(&y);
    let mut out = Vec::with_capacity(names.len());
    let mut one = |i: usize| {
        Some(match pairs.next()? {
            (TrackItem::Size(a), TrackItem::Size(b)) => TrackItem::Size(size(a, b)),
            (TrackItem::Repeat(n, a), TrackItem::Repeat(m, b)) if n == m && depth == 0 => {
                let inner = match &tracks_of(names)[i] {
                    TrackItem::Repeat(_, inner) => inner.clone(),
                    _ => return None,
                };
                TrackItem::Repeat(*n, zip_tracks(a, b, &inner, size, 1)?.into())
            }
            _ => return None,
        })
    };
    let mut at = 0;
    for item in names {
        if let TrackItem::Names(_) = item {
            out.push(item.clone());
        } else {
            out.push(one(at)?);
            at += 1;
        }
    }
    Some(out)
}

fn tracks_of(v: &[TrackItem]) -> Vec<&TrackItem> {
    v.iter().filter(|i| !matches!(i, TrackItem::Names(_))).collect()
}

/// Dos tamanos de pista con `breadth` en cada anchura; lo que no se deja mezclar es `other`.
fn sizes(a: &TrackSize, b: &TrackSize, breadth: impl Fn(&TrackBreadth, &TrackBreadth) -> Option<TrackBreadth>, other: &TrackSize) -> TrackSize {
    match (a, b) {
        (TrackSize::Breadth(a), TrackSize::Breadth(b)) => breadth(a, b).map(TrackSize::Breadth),
        (TrackSize::MinMax(a, c), TrackSize::MinMax(b, d)) => breadth(a, b).zip(breadth(c, d)).map(|(x, y)| TrackSize::MinMax(x, y)),
        _ => None,
    }
    .unwrap_or_else(|| other.clone())
}

pub(crate) fn lerp_tracks(a: &[TrackItem], b: &[TrackItem], t: f32) -> Option<Vec<TrackItem>> {
    let breadth = |a: &TrackBreadth, b: &TrackBreadth| match (a, b) {
        (TrackBreadth::Flex(a), TrackBreadth::Flex(b)) => Some(TrackBreadth::Flex(mix(*a, *b, t).max(0.0))),
        (TrackBreadth::Length(x), TrackBreadth::Length(y)) => x.lerp(y, t).map(TrackBreadth::Length),
        _ => None,
    };
    let near = if t < 0.5 { a } else { b };
    zip_tracks(a, b, near, &|a, b| sizes(a, b, breadth, if t < 0.5 { a } else { b }), 0)
}

pub(crate) fn add_tracks(under: &[TrackItem], over: &[TrackItem]) -> Option<Vec<TrackItem>> {
    let breadth = |a: &TrackBreadth, b: &TrackBreadth| match (a, b) {
        (TrackBreadth::Flex(a), TrackBreadth::Flex(b)) => Some(TrackBreadth::Flex(a + b)),
        (TrackBreadth::Length(x), TrackBreadth::Length(y)) => x.add(y).map(TrackBreadth::Length),
        _ => None,
    };
    zip_tracks(under, over, over, &|a, b| sizes(a, b, breadth, b), 0)
}
