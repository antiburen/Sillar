//! Evaluacion de las reglas de plural de CLDR.

use crate::data;

/// Operandos de las reglas de plural (UTS 35): i, v, w, f, t y exponente.
#[derive(Clone, Copy, Default, Debug)]
pub struct Operands {
    pub i: u64,
    pub v: u32,
    pub w: u32,
    pub f: u64,
    pub t: u64,
    /// Exponente de la notacion compacta o cientifica; negativo en `5E-1`.
    pub e: i32,
}

impl Operands {
    pub fn new(int: &str, frac: &str, exp: i32) -> Operands {
        let num = |s: &str| s.bytes().fold(0u64, |a, c| a.wrapping_mul(10).wrapping_add((c - b'0') as u64));
        // Como ICU, que guarda el entero en 64 bits: solo cuentan las ultimas 18 cifras (1e18 es `one`
        // en frances, igual que en Chrome).
        let tail = |s: &'_ str| -> u64 { num(&s[s.len().saturating_sub(18)..]) };
        let trimmed = frac.trim_end_matches('0');
        Operands { i: tail(int), v: frac.len() as u32, w: trimmed.len() as u32, f: tail(frac), t: tail(trimmed), e: exp }
    }
}

pub const ORDER: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

fn rules(tag: &str, ordinal: bool) -> &'static str {
    let t = data::table(if ordinal { "plo" } else { "plc" });
    t.get_str(tag).or_else(|| t.get_str(tag.split('-').next().unwrap_or(""))).unwrap_or("")
}

/// Evalua `a = 1,3..5`, `n % 10 != 2`...
fn relation(s: &str, o: &Operands) -> bool {
    let (neg, lhs, rhs) = match s.split_once("!=") {
        Some((l, r)) => (true, l, r),
        None => match s.split_once('=') {
            Some((l, r)) => (false, l, r),
            None => return false,
        },
    };
    let (name, modulo) = match lhs.split_once('%') {
        Some((n, m)) => (n.trim(), m.trim().parse::<u64>().ok()),
        None => (lhs.trim(), None),
    };
    let value = match name {
        // `n` con decimales no nulos no es igual a ningun entero.
        "n" if o.w != 0 => return neg,
        "n" | "i" => o.i,
        "v" => o.v as u64,
        "w" => o.w as u64,
        "f" => o.f,
        "t" => o.t,
        // Un exponente negativo no esta en ninguna lista de CLDR.
        "e" | "c" => match u64::try_from(o.e) {
            Ok(e) => e,
            Err(_) => return neg,
        },
        _ => return false,
    };
    let value = match modulo {
        Some(m) if m != 0 => value % m,
        _ => value,
    };
    let hit = rhs.split(',').any(|r| match r.trim().split_once("..") {
        Some((a, b)) => matches!((a.parse::<u64>(), b.parse::<u64>()), (Ok(a), Ok(b)) if (a..=b).contains(&value)),
        None => r.trim().parse::<u64>() == Ok(value),
    });
    hit != neg
}

fn matches(rule: &str, o: &Operands) -> bool {
    rule.split(" or ").any(|and| and.split(" and ").all(|r| relation(r, o)))
}

/// Categoria de plural de unos operandos en un idioma con datos.
pub fn category(tag: &str, ordinal: bool, o: &Operands) -> &'static str {
    // Como ICU, las categorias se prueban por orden alfabetico, no en el de CLDR: en frances
    // `many` (exponentes fuera de 0..5) va antes que `one`, y `5E-1` o `1E21` son `many`.
    let rules = rules(tag, ordinal);
    let mut cats: Vec<(&str, &str)> = rules.split(';').filter_map(|r| r.split_once(':')).collect();
    cats.sort_by_key(|c| c.0);
    for (cat, rule) in cats {
        if matches(rule, o) {
            return ORDER.iter().find(|c| **c == cat).copied().unwrap_or("other");
        }
    }
    "other"
}

pub fn categories(tag: &str, ordinal: bool) -> Vec<&'static str> {
    let rules = rules(tag, ordinal);
    ORDER.iter().filter(|c| **c == "other" || rules.split(';').any(|r| r.split(':').next() == Some(**c))).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cldr_rules() {
        let c = |tag: &str, ord: bool, int: &str, frac: &str| category(tag, ord, &Operands::new(int, frac, 0));
        assert_eq!(c("en", false, "1", ""), "one");
        assert_eq!(c("en", false, "1", "0"), "other");
        assert_eq!(c("es", false, "1", "0"), "one");
        assert_eq!(c("es", false, "1000000", ""), "many");
        assert_eq!(c("fr", false, "0", ""), "one");
        assert_eq!(c("fr", false, "1", "5"), "one");
        assert_eq!(c("pt-PT", false, "0", ""), "other");
        assert_eq!(c("pt", false, "0", ""), "one");
        assert_eq!(c("en", true, "22", ""), "two");
        assert_eq!(c("en", true, "13", ""), "other");
        assert_eq!(c("ca", true, "3", ""), "one");
        assert_eq!(c("eu", false, "2", ""), "other");
        assert_eq!(categories("en", true), ["one", "two", "few", "other"]);
    }
}
