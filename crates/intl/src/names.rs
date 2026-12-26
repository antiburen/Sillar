//! Nombres de idiomas, regiones, escrituras, monedas, calendarios y campos de fecha.

use crate::data::Node;
use crate::locale;
use crate::pattern::fill_str;

pub struct DisplayNames {
    pub locale: String,
    pub node: Node,
    pub style: &'static str,
    pub kind: &'static str,
    pub fallback: &'static str,
    pub language_display: &'static str,
}

const DATE_FIELDS: [&str; 12] = ["era", "year", "quarter", "month", "weekOfYear", "weekday", "day", "dayPeriod", "hour", "minute", "second", "timeZoneName"];

impl DisplayNames {
    fn language(&self, tag: &locale::Tag) -> Option<String> {
        let names = self.node.sub("dn.lang");
        let mut rest: Vec<String> = Vec::new();
        let mut base = None;
        let dialect = self.language_display == "dialect";
        // Un nombre que cubra toda la etiqueta, o el del idioma y lo demas entre parentesis.
        let tries: [(bool, bool); 2] = [(!tag.script.is_empty(), !tag.region.is_empty()), (false, false)];
        for (sc, rg) in tries {
            if (sc && tag.script.is_empty()) || (rg && tag.region.is_empty()) || ((sc || rg) && !dialect) {
                continue;
            }
            let mut k = tag.lang.clone();
            if sc {
                k.push('-');
                k.push_str(&tag.script);
            }
            if rg {
                k.push('-');
                k.push_str(&tag.region);
            }
            if let Some(n) = names.get_str(&k) {
                base = Some(n.to_string());
                if !sc && !tag.script.is_empty() {
                    rest.push(self.node.sub("dn.script").get_str(&tag.script).unwrap_or(&tag.script).to_string());
                }
                if !rg && !tag.region.is_empty() {
                    rest.push(self.node.sub("dn.region").get_str(&tag.region).unwrap_or(&tag.region).to_string());
                }
                break;
            }
        }
        let base = base?;
        rest.extend(tag.variants.iter().cloned());
        if rest.is_empty() {
            return Some(base);
        }
        let pats = self.node.sub("dn.pat");
        let mut joined = rest[0].clone();
        for r in &rest[1..] {
            joined = fill_str(pats.s(1), &[&joined, r]);
        }
        Some(fill_str(pats.s(0), &[&base, &joined]))
    }

    /// Codigo canonico y nombre, si lo hay. Err si el codigo no es valido.
    // El unico fallo es un codigo mal formado, que el motor convierte en `RangeError`.
    #[allow(clippy::result_unit_err)]
    pub fn of(&self, code: &str) -> Result<(String, Option<String>), ()> {
        let alpha = |s: &str, n: usize| s.len() == n && s.bytes().all(|c| c.is_ascii_alphabetic());
        match self.kind {
            "language" => {
                let t = locale::Tag::parse(code).ok_or(())?;
                if !t.kw.is_empty() || !t.attrs.is_empty() || t.t.is_some() || !t.other.is_empty() || !t.private.is_empty() {
                    return Err(());
                }
                let mut t = t;
                t.canonicalize();
                let name = self.language(&t);
                Ok((t.to_string(), name))
            }
            "region" => {
                if !(alpha(code, 2) || (code.len() == 3 && code.bytes().all(|c| c.is_ascii_digit()))) {
                    return Err(());
                }
                let c = code.to_ascii_uppercase();
                let t = self.node.sub("dn.region");
                let short = if self.style == "long" { None } else { t.get_str(&format!("{c}-short")) };
                let name = short.or(t.get_str(&c)).map(str::to_string);
                Ok((c, name))
            }
            "script" => {
                if !alpha(code, 4) {
                    return Err(());
                }
                let c = format!("{}{}", code[..1].to_ascii_uppercase(), code[1..].to_ascii_lowercase());
                let name = self.node.sub("dn.script").get_str(&c).map(str::to_string);
                Ok((c, name))
            }
            "currency" => {
                if !alpha(code, 3) {
                    return Err(());
                }
                let c = code.to_ascii_uppercase();
                // Como en los demas navegadores, el nombre no depende del estilo.
                let name = self.node.sub("c.name").get_str(&c).map(str::to_string);
                Ok((c, name))
            }
            "calendar" => {
                if !locale::is_type(code) {
                    return Err(());
                }
                let c = code.to_ascii_lowercase();
                let name = self.node.sub("dn.cal").get_str(&c).map(str::to_string);
                Ok((c, name))
            }
            _ => {
                if !DATE_FIELDS.contains(&code) {
                    return Err(());
                }
                Ok((code.to_string(), self.node.sub("dn.field").get_str(&format!("{code}-{}", self.style)).map(str::to_string)))
            }
        }
    }
}
