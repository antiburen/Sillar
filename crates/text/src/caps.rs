//! `font-variant-caps` (css-fonts-4 6.6): los rasgos de la fuente y, donde le faltan, las
//! versalitas simuladas con sus propias mayusculas en pequeno.

use crate::font::Tag;
use crate::unicode::segment::grapheme_boundaries;
use std::ops::Range;

/// El tamano de una versalita simulada, en partes del de su texto: el de Chrome.
pub(crate) const SMALL_CAPS_SCALE: f32 = 0.7;

/// El valor de `font-variant-caps`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Caps {
    #[default]
    Normal,
    Small,
    AllSmall,
    Petite,
    AllPetite,
    Unicase,
    Titling,
}

/// Como se consigue en una fuente.
pub(crate) struct CapsPlan {
    /// Los rasgos que se le piden.
    pub features: Vec<(Tag, u32)>,
    /// Que letras se simulan: las minusculas, las mayusculas.
    pub lower: bool,
    pub upper: bool,
}

impl Caps {
    /// `has` dice si la fuente declara un rasgo; se mira por la fuente entera, no por letra.
    /// `synthesis` es `font-synthesis-small-caps`.
    pub(crate) fn plan(self, has: impl Fn(&[u8; 4]) -> bool, synthesis: bool) -> CapsPlan {
        let mut plan = CapsPlan { features: Vec::new(), lower: false, upper: false };
        let mut on = |tag: &[u8; 4]| {
            let there = has(tag);
            if there {
                plan.features.push((Tag(*tag), 1));
            }
            there
        };
        // Las versalitas de las mayusculas y de las minusculas, cada una por su rasgo.
        let (upper, lower) = match self {
            Self::Normal => (false, false),
            Self::Small => (false, !on(b"smcp")),
            Self::AllSmall => (!on(b"c2sc"), !on(b"smcp")),
            // Sin las suyas, las pequenas hacen de diminutas.
            Self::Petite => (false, !on(b"pcap") && !on(b"smcp")),
            Self::AllPetite => (!on(b"c2pc") && !on(b"c2sc"), !on(b"pcap") && !on(b"smcp")),
            // Solo las mayusculas pasan a versalitas.
            Self::Unicase => (!on(b"unic") && !on(b"c2sc"), false),
            Self::Titling => {
                on(b"titl");
                (false, false)
            }
        };
        (plan.upper, plan.lower) = (upper && synthesis, lower && synthesis);
        plan
    }
}

/// `text[range]` en partes seguidas que se dibujan como estan o como versalitas simuladas (`true`).
/// Lo que no tiene caja, o cuya mayuscula no esta en la fuente (`covers`), se queda como esta.
pub(crate) fn segments(text: &str, range: Range<usize>, plan: &CapsPlan, covers: impl Fn(char) -> bool) -> Vec<(Range<usize>, bool)> {
    if !plan.lower && !plan.upper {
        return vec![(range, false)];
    }
    let sub = &text[range.clone()];
    let mut out: Vec<(Range<usize>, bool)> = Vec::new();
    for w in grapheme_boundaries(sub).windows(2) {
        let g = &sub[w[0]..w[1]];
        let Some(first) = g.chars().next() else { continue };
        let lowercase = !first.to_uppercase().eq([first]);
        let uppercase = first.is_uppercase() && !first.to_lowercase().eq([first]);
        let small = (plan.lower && lowercase || plan.upper && uppercase) && g.chars().flat_map(char::to_uppercase).all(&covers);
        let r = range.start + w[0]..range.start + w[1];
        match out.last_mut() {
            Some(last) if last.1 == small => last.0.end = r.end,
            _ => out.push((r, small)),
        }
    }
    out
}

/// Las mayusculas de `text`, con las mismas reglas que `text-transform`, y por cada byte suyo el
/// del original del que sale.
pub(crate) fn uppercased(text: &str) -> (String, Vec<usize>) {
    let (mut out, mut from) = (String::with_capacity(text.len()), Vec::with_capacity(text.len()));
    for (at, c) in text.char_indices() {
        out.extend(c.to_uppercase());
        from.resize(out.len(), at);
    }
    (out, from)
}
