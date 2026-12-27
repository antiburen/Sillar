//! De que texto salio cada glifo, visto desde la fuente: por `cmap` y, para las ligaduras y las
//! formas que solo da GSUB, volviendo por las sustituciones.

use sillar_text::Font;
use std::collections::BTreeMap;

/// Sustituciones que se guardan, como mucho.
const MAX_SUBSTITUTIONS: usize = 200_000;

/// Cuanto se fia uno del texto de un glifo: menos es mejor.
const PLAIN: u8 = 0;
const SUBSTITUTED: u8 = 1;
const PRESENTATION: u8 = 2;
const PRIVATE: u8 = 3;

fn from_cmap(cp: u32) -> Option<(u8, String)> {
    let ligature = ["ff", "fi", "fl", "ffi", "ffl", "st", "st"];
    if let Some(text) = cp.checked_sub(0xFB00).and_then(|i| ligature.get(i as usize)) {
        return Some((PRESENTATION, (*text).into()));
    }
    let c = char::from_u32(cp).filter(|c| *c == '\t' || !c.is_control())?;
    let rank = match cp {
        0xFB00..=0xFB4F | 0xFE70..=0xFEFE => PRESENTATION,
        0xE000..=0xF8FF | 0xF_0000.. => PRIVATE,
        _ => PLAIN,
    };
    Some((rank, c.into()))
}

/// El texto de cada glifo del que se sabe.
pub(crate) fn texts(font: &Font) -> BTreeMap<u16, String> {
    // Por glifo: lo fiable, el caracter (el menor gana) y el texto.
    let mut known: BTreeMap<u16, (u8, u32, String)> = BTreeMap::new();
    font.for_each_char(&mut |cp, gid| {
        if gid != 0
            && let Some((rank, text)) = from_cmap(cp)
            && known.get(&gid).is_none_or(|k| (rank, cp) < (k.0, k.1))
        {
            known.insert(gid, (rank, cp, text));
        }
    });
    let mut substitutions: Vec<(u16, Vec<u16>)> = Vec::new();
    font.for_each_substitution(&mut |out, from| {
        if substitutions.len() < MAX_SUBSTITUTIONS && known.get(&out).is_none_or(|k| k.0 > SUBSTITUTED) {
            substitutions.push((out, from.to_vec()));
        }
    });
    // Las sustituciones se encadenan: unas pocas vueltas bastan.
    for _ in 0..4 {
        let mut changed = false;
        for (out, from) in &substitutions {
            if from.is_empty() || known.get(out).is_some_and(|k| k.0 <= SUBSTITUTED) {
                continue;
            }
            let mut text = String::new();
            if from.iter().all(|g| known.get(g).map(|k| text.push_str(&k.2)).is_some()) && text.len() <= 64 {
                known.insert(*out, (SUBSTITUTED, 0, text));
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut out: BTreeMap<u16, String> = known.into_iter().map(|(g, k)| (g, k.2)).collect();
    // El resto de una descomposicion no anade nada: un espacio sin anchura.
    for (glyph, from) in substitutions {
        if from.is_empty() {
            out.entry(glyph).or_insert_with(|| "\u{200B}".into());
        }
    }
    out
}
