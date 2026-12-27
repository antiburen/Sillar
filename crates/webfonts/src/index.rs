//! Que caras de una familia cubren un caracter, sin recorrerlas todas, y las claves con que las
//! ven los scripts.

use crate::limits::MAX_GROUP_RANGES;
use sillar_css::FontFaceRule;
use sillar_text::FontStyle;
use std::collections::{BTreeMap, HashMap};
use std::rc::{Rc, Weak};

/// Las caras de una familia con el mismo estilo y los mismos pesos: forman una sola fuente,
/// repartida por `unicode-range`.
pub(crate) struct Group {
    pub style: FontStyle,
    pub weight: (f32, f32),
    /// Todas sus caras, en orden de declaracion.
    pub faces: Vec<usize>,
    /// Las que no tienen `unicode-range`: lo cubren todo.
    pub any: Vec<usize>,
    /// Los rangos de las demas, por su principio: (principio, fin, cara).
    spans: Vec<(u32, u32, usize)>,
    /// El mayor fin hasta cada posicion de `spans`: hasta donde hay que mirar atras.
    reach: Vec<u32>,
}

impl Group {
    /// Llama a `hit` (quiza varias veces) con cada cara con un rango que contiene alguno de
    /// `chars`, ordenados y sin repetir. Devuelve los pasos dados, que estan acotados: del orden
    /// de los rangos mas los caracteres, aunque todos los rangos se solapen.
    pub fn covered(&self, chars: &[u32], mut hit: impl FnMut(usize)) -> usize {
        // Caracter a caracter mientras salga mas barato que pasar una vez por todos los rangos.
        let mut steps = 0;
        for &c in chars {
            let mut k = self.spans.partition_point(|s| s.0 <= c);
            steps += 1;
            while k > 0 && self.reach[k - 1] >= c && steps <= self.spans.len() {
                k -= 1;
                steps += 1;
                if self.spans[k].1 >= c {
                    hit(self.spans[k].2);
                }
            }
            if steps > self.spans.len() {
                // Rangos y caracteres van ordenados: basta una pasada por los dos.
                let mut next = 0;
                for &(lo, hi, i) in &self.spans {
                    next += chars[next..].iter().take_while(|&&c| c < lo).count();
                    if chars.get(next).is_some_and(|&c| c <= hi) {
                        hit(i);
                    }
                }
                return steps + self.spans.len() + next;
            }
        }
        steps
    }
}

pub(crate) fn style_of(s: sillar_css::values::FontStyle) -> FontStyle {
    match s {
        sillar_css::values::FontStyle::Normal => FontStyle::Normal,
        sillar_css::values::FontStyle::Italic => FontStyle::Italic,
        sillar_css::values::FontStyle::Oblique(_) => FontStyle::Oblique,
    }
}

/// Reparte las caras de una familia en sus grupos.
pub(crate) fn groups<'a>(faces: impl Iterator<Item = (usize, &'a FontFaceRule)>) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    let mut at = HashMap::new();
    for (i, rule) in faces {
        let style = style_of(rule.style);
        let n = *at.entry((style as u8, rule.weight.0.to_bits(), rule.weight.1.to_bits())).or_insert_with(|| {
            out.push(Group { style, weight: rule.weight, faces: Vec::new(), any: Vec::new(), spans: Vec::new(), reach: Vec::new() });
            out.len() - 1
        });
        let g = &mut out[n];
        g.faces.push(i);
        if rule.unicode_range.is_empty() || g.spans.len() + rule.unicode_range.len() > MAX_GROUP_RANGES {
            g.any.push(i);
        } else {
            g.spans.extend(rule.unicode_range.iter().map(|r| (r.0, r.1, i)));
        }
    }
    for g in &mut out {
        g.spans.sort_unstable();
        let mut far = 0;
        g.reach = g
            .spans
            .iter()
            .map(|s| {
                far = far.max(s.1);
                far
            })
            .collect();
    }
    out
}

/// La clave con que los scripts ven cada cara: un contador, la misma mientras la cara exista.
#[derive(Default)]
pub struct FaceKeys {
    /// Por la direccion de la regla, que no se reutiliza mientras `by_key` la retenga.
    by_rule: HashMap<*const FontFaceRule, u32>,
    by_key: BTreeMap<u32, Weak<FontFaceRule>>,
    last: u32,
    /// Con cuantas claves toca soltar las de caras que ya no existen.
    sweep: usize,
}

impl FaceKeys {
    pub fn key(&mut self, rule: &Rc<FontFaceRule>) -> u32 {
        if let Some(&k) = self.by_rule.get(&Rc::as_ptr(rule)) {
            return k;
        }
        if self.by_key.len() >= self.sweep.max(256) {
            self.by_key.retain(|_, w| w.strong_count() > 0);
            let kept = &self.by_key;
            self.by_rule.retain(|_, k| kept.contains_key(k));
            self.sweep = 2 * self.by_key.len();
        }
        self.last += 1;
        self.by_rule.insert(Rc::as_ptr(rule), self.last);
        self.by_key.insert(self.last, Rc::downgrade(rule));
        self.last
    }

    /// La cara de `old` pasa a ser `new`, con la misma clave.
    pub fn rekey(&mut self, old: &Rc<FontFaceRule>, new: &Rc<FontFaceRule>) {
        if let Some(k) = self.by_rule.remove(&Rc::as_ptr(old)) {
            self.by_rule.insert(Rc::as_ptr(new), k);
            self.by_key.insert(k, Rc::downgrade(new));
        }
    }

    pub fn rule(&self, key: usize) -> Option<Rc<FontFaceRule>> {
        self.by_key.get(&u32::try_from(key).ok()?)?.upgrade()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Con rangos solapados o metidos unos en otros, cada caracter da todas las caras que lo
    /// contienen y ninguna mas.
    #[test]
    fn overlapping_ranges_give_every_face_that_covers() {
        let css: String = ["U+0-64", "U+A-14", "U+32-3C,U+70"].iter().map(|r| format!("@font-face{{font-family:f;src:url(a);unicode-range:{r}}}")).collect();
        let sheet = sillar_css::StyleSheet::parse(&css, Default::default());
        let rules = sheet.rules.iter().filter_map(|r| if let sillar_css::CssRule::FontFace(f) = r { Some(&**f) } else { None });
        let groups = groups(rules.enumerate());
        let covering = |chars: &[u32]| {
            let mut found = Vec::new();
            groups[0].covered(chars, |i| found.push(i));
            found.sort_unstable();
            found.dedup();
            found
        };
        assert_eq!(groups.len(), 1);
        for (c, want) in [(0, vec![0]), (0x0f, vec![0, 1]), (0x37, vec![0, 2]), (0x64, vec![0]), (0x65, vec![]), (0x70, vec![2]), (0x71, vec![])] {
            assert_eq!(covering(&[c]), want, "U+{c:X}");
        }
        // Muchos a la vez: la misma respuesta por la pasada unica.
        assert_eq!(covering(&[0, 0x0f, 0x37, 0x70, 0x71]), [0, 1, 2]);
        assert_eq!(covering(&[0x65, 0x71]), [] as [usize; 0]);
    }

    /// Con miles de caras de rangos anchos solapados y un texto largo, los pasos no son el
    /// producto de las dos cosas sino su suma.
    #[test]
    fn a_search_takes_steps_for_the_ranges_plus_the_characters() {
        let ranges: Vec<String> = (0..50).map(|k| format!("U+{:X}-{:X}", k * 2, 0x2_0000 + k)).collect();
        let css: String = (0..1000).map(|_| format!("@font-face{{font-family:f;src:url(a);unicode-range:{}}}", ranges.join(","))).collect();
        let sheet = sillar_css::StyleSheet::parse(&css, Default::default());
        let rules = sheet.rules.iter().filter_map(|r| if let sillar_css::CssRule::FontFace(f) = r { Some(&**f) } else { None });
        let groups = groups(rules.enumerate());
        let chars: Vec<u32> = (0x100..0x100 + 100_000).collect();
        let mut hits = vec![false; 1000];
        let steps = groups[0].covered(&chars, |i| hits[i] = true);
        assert!(hits.iter().all(|&h| h));
        assert!(steps <= 2 * 50_000 + chars.len() + 2, "{steps}");
    }
}
