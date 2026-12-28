//! `font-variant-ligatures`, `-numeric` y `-east-asian` (css-fonts-4 6.4, 6.7 y 6.10), y la
//! abreviatura `font-variant`. Cada una es un juego de grupos de palabras de los que vale una como
//! mucho; cada palabra pide rasgos OpenType.

use crate::context::Ctx;
use crate::parser::Parser;
use crate::properties::LonghandId;
use crate::properties::PropertyValue as V;
use crate::util::lower;
use crate::values::{CssValue, FontVariantCaps};

type Word = (&'static str, &'static [(&'static [u8; 4], u32)]);

/// Los grupos de cada propiedad, en el orden en que se escriben.
const LIGATURES: &[&[Word]] = &[
    &[("common-ligatures", &[(b"liga", 1), (b"clig", 1)]), ("no-common-ligatures", &[(b"liga", 0), (b"clig", 0)])],
    &[("discretionary-ligatures", &[(b"dlig", 1)]), ("no-discretionary-ligatures", &[(b"dlig", 0)])],
    &[("historical-ligatures", &[(b"hlig", 1)]), ("no-historical-ligatures", &[(b"hlig", 0)])],
    &[("contextual", &[(b"calt", 1)]), ("no-contextual", &[(b"calt", 0)])],
];
const NUMERIC: &[&[Word]] = &[
    &[("lining-nums", &[(b"lnum", 1)]), ("oldstyle-nums", &[(b"onum", 1)])],
    &[("proportional-nums", &[(b"pnum", 1)]), ("tabular-nums", &[(b"tnum", 1)])],
    &[("diagonal-fractions", &[(b"frac", 1)]), ("stacked-fractions", &[(b"afrc", 1)])],
    &[("ordinal", &[(b"ordn", 1)])],
    &[("slashed-zero", &[(b"zero", 1)])],
];
const EAST_ASIAN: &[&[Word]] = &[
    &[
        ("jis78", &[(b"jp78", 1)]),
        ("jis83", &[(b"jp83", 1)]),
        ("jis90", &[(b"jp90", 1)]),
        ("jis04", &[(b"jp04", 1)]),
        ("simplified", &[(b"smpl", 1)]),
        ("traditional", &[(b"trad", 1)]),
    ],
    &[("full-width", &[(b"fwid", 1)]), ("proportional-width", &[(b"pwid", 1)])],
    &[("ruby", &[(b"ruby", 1)])],
];

/// `font-variant-ligatures: none`: todas apagadas. Ningun juego de palabras llena todos los bits.
const NONE: u8 = u8::MAX;
const NONE_FEATURES: &[(&[u8; 4], u32)] = &[(b"liga", 0), (b"clig", 0), (b"dlig", 0), (b"hlig", 0), (b"calt", 0)];

/// El valor de una de las tres propiedades (`K`): 0 es `normal`. Cada grupo ocupa los bits justos
/// para la palabra elegida, contando desde 1, o 0; asi el estilo computado no engorda.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct VariantSet<const K: u8>(u8);

pub type FontVariantLigatures = VariantSet<0>;
pub type FontVariantNumeric = VariantSet<1>;
pub type FontVariantEastAsian = VariantSet<2>;

impl<const K: u8> VariantSet<K> {
    pub const NORMAL: Self = Self(0);

    fn groups() -> &'static [&'static [Word]] {
        match K {
            0 => LIGATURES,
            1 => NUMERIC,
            _ => EAST_ASIAN,
        }
    }

    /// Cada grupo con lo que hay guardado para el.
    fn chosen(self) -> impl Iterator<Item = (&'static [Word], u8, usize)> {
        let mut shift = 0;
        Self::groups().iter().map(move |group| {
            let at = shift;
            let width = usize::BITS - group.len().leading_zeros();
            shift += width;
            let value = if self.0 == NONE { 0 } else { self.0 >> at & ((1 << width) - 1) };
            (*group, value, at as usize)
        })
    }

    /// Anade la palabra `word` (en minusculas); `false` si no es de esta propiedad o su grupo ya
    /// tiene una.
    fn add_word(&mut self, word: &str) -> bool {
        for (group, value, shift) in self.chosen() {
            if let Some(i) = group.iter().position(|w| w.0 == word) {
                let free = self.0 != NONE && value == 0;
                if free {
                    self.0 |= (i as u8 + 1) << shift;
                }
                return free;
            }
        }
        false
    }

    /// Los rasgos OpenType que pide, con su valor.
    pub fn features(self) -> impl Iterator<Item = ([u8; 4], u32)> {
        let off: &[(&[u8; 4], u32)] = if self.0 == NONE { NONE_FEATURES } else { &[] };
        let chosen = self.chosen().flat_map(|(group, value, _)| usize::from(value).checked_sub(1).and_then(|i| group.get(i)).map_or(&[][..], |w| w.1));
        off.iter().copied().chain(chosen.copied()).map(|(tag, value)| (*tag, value))
    }
}

impl<const K: u8> CssValue for VariantSet<K> {
    fn parse(p: &mut Parser, _: &Ctx) -> Option<Self> {
        if p.keyword("normal") {
            return Some(Self::NORMAL);
        }
        if K == 0 && p.keyword("none") {
            return Some(Self(NONE));
        }
        let mut set = Self::NORMAL;
        while p.attempt(|p| set.add_word(&lower(p.ident()?)).then_some(())).is_some() {}
        (set != Self::NORMAL).then_some(set)
    }

    fn write(&self, out: &mut String) {
        if self.0 == NONE {
            return out.push_str("none");
        }
        let start = out.len();
        for (group, value, _) in self.chosen() {
            if let Some(word) = usize::from(value).checked_sub(1).and_then(|i| group.get(i)) {
                if out.len() > start {
                    out.push(' ');
                }
                out.push_str(word.0);
            }
        }
        if out.len() == start {
            out.push_str("normal");
        }
    }
}

/// La abreviatura `font-variant`: sus longhands en el orden en que se escriben. No hay
/// `-alternates`, `-position` ni `-emoji`, y sus palabras se rechazan.
pub(crate) fn shorthand(p: &mut Parser, cx: &Ctx) -> Option<Vec<(LonghandId, V)>> {
    let (mut ligatures, mut caps, mut numeric, mut east) =
        (FontVariantLigatures::NORMAL, FontVariantCaps::Normal, FontVariantNumeric::NORMAL, FontVariantEastAsian::NORMAL);
    if p.keyword("none") {
        ligatures = VariantSet(NONE);
    } else if !p.keyword("normal") {
        let mut words = 0;
        loop {
            if caps == FontVariantCaps::Normal
                && let Some(c) = p.attempt(|p| FontVariantCaps::parse(p, cx).filter(|c| *c != FontVariantCaps::Normal))
            {
                caps = c;
            } else if p
                .attempt(|p| {
                    let word = lower(p.ident()?);
                    (ligatures.add_word(&word) || numeric.add_word(&word) || east.add_word(&word)).then_some(())
                })
                .is_none()
            {
                break;
            }
            words += 1;
        }
        if words == 0 {
            return None;
        }
    }
    Some(vec![
        (LonghandId::font_variant_ligatures, V::font_variant_ligatures(ligatures)),
        (LonghandId::font_variant_caps, V::font_variant_caps(caps)),
        (LonghandId::font_variant_numeric, V::font_variant_numeric(numeric)),
        (LonghandId::font_variant_east_asian, V::font_variant_east_asian(east)),
    ])
}

/// Como se lee `font-variant` de sus longhands (`css`, en su orden): `none` solo vale si lo demas
/// es `normal`.
pub(crate) fn serialize(css: &[String]) -> Option<String> {
    let parts: Vec<&str> = css.iter().map(String::as_str).filter(|v| *v != "normal").collect();
    if parts.contains(&"none") {
        return (parts.len() == 1).then(|| "none".into());
    }
    Some(if parts.is_empty() { "normal".into() } else { parts.join(" ") })
}
