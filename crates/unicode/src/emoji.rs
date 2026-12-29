//! Las propiedades de cadenas de `\p{...}` en modo `v` (ECMA-262, tabla de propiedades binarias de
//! cadenas), sobre las tablas de `emoji_data`.

use crate::emoji_data::*;

const VS16: u32 = 0xFE0F;

/// Los caracteres sueltos de una propiedad y sus cadenas de dos o mas.
#[derive(Default)]
#[doc(hidden)]
pub struct StringProperty {
    pub ranges: Vec<(u32, u32)>,
    pub strings: Vec<Vec<u32>>,
}

fn basic(p: &mut StringProperty) {
    p.ranges.extend_from_slice(BASIC);
    p.strings.extend(BASIC_VS16.iter().flat_map(|&(a, b)| (a..=b).map(|c| vec![c, VS16])));
}

fn keycaps(p: &mut StringProperty) {
    p.strings.extend(KEYCAP_BASES.iter().map(|&c| vec![c, VS16, 0x20E3]));
}

fn modifiers(p: &mut StringProperty) {
    p.strings.extend(MODIFIER_BASES.iter().flat_map(|&(a, b)| (a..=b).flat_map(|c| (0x1F3FB..=0x1F3FF).map(move |m| vec![c, m]))));
}

fn listed(p: &mut StringProperty, table: &[u32]) {
    p.strings.extend(table.split(|&c| c == 0).filter(|s| !s.is_empty()).map(<[u32]>::to_vec));
}

/// La propiedad de cadenas `name`; None si no es una.
#[doc(hidden)]
pub fn string_property(name: &str) -> Option<StringProperty> {
    let mut p = StringProperty::default();
    match name {
        "Basic_Emoji" => basic(&mut p),
        "Emoji_Keycap_Sequence" => keycaps(&mut p),
        "RGI_Emoji_Modifier_Sequence" => modifiers(&mut p),
        "RGI_Emoji_Flag_Sequence" => listed(&mut p, FLAGS),
        "RGI_Emoji_Tag_Sequence" => listed(&mut p, TAGS),
        "RGI_Emoji_ZWJ_Sequence" => listed(&mut p, ZWJ),
        "RGI_Emoji" => {
            basic(&mut p);
            keycaps(&mut p);
            modifiers(&mut p);
            for table in [FLAGS, TAGS, ZWJ] {
                listed(&mut p, table);
            }
        }
        _ => return None,
    }
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los totales de Emoji 17.0, los de cada propiedad y su suma.
    #[test]
    fn every_property_has_all_its_sequences() {
        let size = |name| {
            let p = string_property(name).unwrap_or_default();
            p.ranges.iter().map(|&(a, b)| (b - a + 1) as usize).sum::<usize>() + p.strings.len()
        };
        let parts = [
            ("Basic_Emoji", 1400),
            ("Emoji_Keycap_Sequence", 12),
            ("RGI_Emoji_Modifier_Sequence", 665),
            ("RGI_Emoji_Flag_Sequence", 259),
            ("RGI_Emoji_Tag_Sequence", 3),
            ("RGI_Emoji_ZWJ_Sequence", 1614),
        ];
        for (name, total) in parts {
            assert_eq!(size(name), total, "{name}");
        }
        assert_eq!(size("RGI_Emoji"), parts.iter().map(|p| p.1).sum::<usize>());
        assert!(string_property("Emoji").is_none() && string_property("rgi_emoji").is_none());
    }
}
