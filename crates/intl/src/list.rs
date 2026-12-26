//! Listas («a, b y c») con los patrones de CLDR.

use crate::data::Node;
use crate::pattern::{Part, Piece, pieces};

pub struct ListFormat {
    pub locale: String,
    pub node: Node,
    pub spanish: bool,
    pub kind: &'static str,
    pub style: &'static str,
}

/// En español, «y» pasa a «e» ante el sonido i y «o» a «u» ante el sonido o.
fn spanish_fix(pattern: &str, next: &str) -> String {
    let n = next.to_lowercase();
    let starts = |p: &str| n.starts_with(p);
    if pattern.contains(" y ") && ((starts("hi") && !starts("hia") && !starts("hie")) || (starts("i") && !starts("ia") && !starts("ie"))) {
        return pattern.replace(" y ", " e ");
    }
    if pattern.contains(" o ") && (starts("o") || starts("ho") || starts("8") || n == "11" || starts("11 ")) {
        return pattern.replace(" o ", " u ");
    }
    pattern.to_string()
}

impl ListFormat {
    pub fn parts(&self, items: &[String]) -> Vec<Part> {
        let pats = self.node.sub("l").sub(&format!("{}-{}", &self.kind[..1], self.style));
        let n = items.len();
        match n {
            0 => return Vec::new(),
            1 => return vec![("element", items[0].clone())],
            _ => {}
        }
        // De derecha a izquierda: cada patron une un elemento con lo ya formado.
        let mut acc: Vec<Part> = vec![("element", items[n - 1].clone())];
        for i in (0..n - 1).rev() {
            let raw = if n == 2 {
                pats.s(3)
            } else if i == n - 2 {
                pats.s(2)
            } else if i == 0 {
                pats.s(0)
            } else {
                pats.s(1)
            };
            let pat = if self.spanish && i == n - 2 { spanish_fix(raw, &items[n - 1]) } else { raw.to_string() };
            let mut out = Vec::new();
            let mut tail = Some(std::mem::take(&mut acc));
            for piece in pieces(&pat) {
                match piece {
                    Piece::Lit(l) => out.push(("literal", l.to_string())),
                    Piece::Arg(0) => out.push(("element", items[i].clone())),
                    Piece::Arg(_) => out.extend(tail.take().unwrap_or_default()),
                }
            }
            acc = out;
        }
        acc
    }
}
