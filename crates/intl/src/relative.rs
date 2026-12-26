//! Tiempos relativos («hace 2 dias») con los patrones de CLDR.

use crate::number::{Dec, NumberFormat};
use crate::pattern::{Part, Piece, pieces};
use crate::plural;

pub struct Relative {
    pub nf: NumberFormat,
    pub style: &'static str,
    pub numeric: &'static str,
}

pub const REL_UNITS: [&str; 8] = ["second", "minute", "hour", "day", "week", "month", "quarter", "year"];

impl Relative {
    /// Partes y, para las numericas, la unidad.
    pub fn parts(&self, value: f64, unit: &'static str) -> (Vec<Part>, Vec<&'static str>) {
        let t = self.nf.node.sub("r");
        let key = format!("{unit}-{}", &self.style[..1]);
        if self.numeric == "auto" && value.fract() == 0.0 && value.abs() <= 2.0 {
            let v = value as i32;
            if let Some(s) = t.get_str(&format!("{key}/{v}")) {
                return (vec![("literal", s.to_string())], vec![""]);
            }
        }
        let past = value.is_sign_negative();
        let d = Dec::from_f64(value.abs());
        let (num, ops) = (self.nf.parts(&d), self.nf.operands(&d));
        let cat = plural::category(self.nf.data, false, &ops);
        let dir = if past { "p" } else { "f" };
        let pat = t.get_str(&format!("{key}/{dir}-{cat}")).or(t.get_str(&format!("{key}/{dir}-other"))).unwrap_or("{0}");
        let mut out = Vec::new();
        let mut units = Vec::new();
        for piece in pieces(pat) {
            match piece {
                Piece::Lit(l) => {
                    out.push(("literal", l.to_string()));
                    units.push("");
                }
                Piece::Arg(_) => {
                    for p in &num {
                        out.push(p.clone());
                        units.push(unit);
                    }
                }
            }
        }
        (out, units)
    }
}
