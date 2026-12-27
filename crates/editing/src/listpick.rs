//! Elegir en un `<select>` como Chrome: varias con Ctrl y Mayus en una lista, y por lo tecleado.

use std::time::{Duration, Instant};

use sillar_dom::{Document, NodeId};

use crate::forms::{Choice, Forms, choices};

/// Letras seguidas que se guardan.
const TYPED: usize = 64;
/// Lo tecleado se olvida pasado este tiempo sin otra tecla.
const AHEAD: Duration = Duration::from_secs(1);

/// Por donde va quien elige.
#[derive(Default)]
pub(crate) struct Picking {
    /// El `<select>` de lo de abajo, su fila fija (desde la que se extiende con Mayus) y la ultima.
    ends: Option<(NodeId, usize, usize)>,
    typed: String,
    at: Option<(NodeId, Instant)>,
}

/// La fila se puede elegir.
fn free(c: &Choice) -> bool {
    !c.disabled && !c.header
}

impl Forms {
    /// Clic en la fila `i` de una lista: lo que queda elegido. Con `ctrl` la pone o la quita; con
    /// `shift`, todas hasta la ultima pulsada.
    pub fn list_click(&mut self, doc: &Document, n: NodeId, i: usize, ctrl: bool, shift: bool) -> Vec<usize> {
        let list = choices(doc, n);
        if doc.attr(n, "multiple").is_none() {
            return vec![i];
        }
        let mut picked = self.selected(doc, n, &list);
        let anchor = match self.picking.ends {
            Some((m, anchor, _)) if m == n => anchor,
            _ => picked.first().copied().unwrap_or(i),
        };
        if shift {
            if !ctrl {
                picked.clear();
            }
            picked.extend((anchor.min(i)..=anchor.max(i)).filter(|&k| list.get(k).is_some_and(free)));
        } else if ctrl {
            match picked.iter().position(|&p| p == i) {
                Some(at) => {
                    picked.remove(at);
                }
                None => picked.push(i),
            }
        } else {
            picked = vec![i];
        }
        picked.sort_unstable();
        picked.dedup();
        self.picking.ends = Some((n, if shift { anchor } else { i }, i));
        picked
    }

    /// Flecha en un `<select>`: pasa a la siguiente que se puede elegir; en una lista multiple, con
    /// `shift` extiende. `None` si no hay mas.
    pub fn list_arrow(&mut self, doc: &Document, n: NodeId, down: bool, shift: bool) -> Option<Vec<usize>> {
        let list = choices(doc, n);
        let multiple = doc.attr(n, "multiple").is_some();
        let chosen = self.selected(doc, n, &list);
        let (anchor, active) = match self.picking.ends {
            Some((m, anchor, active)) if m == n && multiple => (Some(anchor), Some(active)),
            _ => (chosen.first().copied(), chosen.first().copied()),
        };
        let next = match active {
            None => list.iter().position(free),
            Some(at) if down => (at + 1..list.len()).find(|&k| free(&list[k])),
            Some(at) => (0..at.min(list.len())).rev().find(|&k| free(&list[k])),
        }?;
        let anchor = anchor.filter(|_| shift && multiple).unwrap_or(next);
        self.picking.ends = Some((n, anchor, next));
        Some((anchor.min(next)..=anchor.max(next)).filter(|&k| free(&list[k])).collect())
    }

    /// Una letra tecleada en un `<select>` que va por la fila `from`: la fila que le toca. Las
    /// seguidas suman; la misma repetida recorre las que empiezan por ella.
    pub fn type_ahead(&mut self, n: NodeId, list: &[Choice], from: Option<usize>, c: char, now: Instant) -> Option<usize> {
        let fresh = !matches!(self.picking.at, Some((m, at)) if m == n && now.saturating_duration_since(at) < AHEAD);
        if fresh {
            self.picking.typed.clear();
        }
        self.picking.at = Some((n, now));
        if self.picking.typed.is_empty() && c.is_whitespace() {
            return None;
        }
        if self.picking.typed.chars().count() < TYPED {
            self.picking.typed.extend(c.to_lowercase());
        }
        let mut letters = self.picking.typed.chars();
        let first = letters.next()?;
        // La misma letra: la siguiente; otra cosa: desde la de ahora, que puede seguir valiendo.
        let (wanted, skip) = if letters.all(|l| l == first) { (first.to_string(), 1) } else { (self.picking.typed.clone(), 0) };
        let start = from.map_or(0, |f| f + skip);
        let found =
            (0..list.len()).map(|k| (start + k) % list.len()).find(|&k| free(&list[k]) && list[k].label.trim_start().to_lowercase().starts_with(&wanted));
        if let Some(i) = found {
            self.picking.ends = Some((n, i, i));
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(html: &str) -> (Document, NodeId, Forms) {
        let doc = sillar_html::parse_document(html, sillar_html::ParserOptions::default());
        let n = doc.element_by_id("s").unwrap();
        let mut f = Forms::default();
        f.register(&doc, n);
        (doc, n, f)
    }

    #[test]
    fn typed_letters_add_up_and_a_repeated_one_cycles() {
        let (doc, n, mut f) = list("<select id=s><option>alfa<option>beta<option disabled>boro<option>bravo<option>gamma</select>");
        let rows = choices(&doc, n);
        let t = Instant::now();
        let later = |ms| t + Duration::from_millis(ms);
        assert_eq!(f.type_ahead(n, &rows, Some(0), 'b', t), Some(1));
        assert_eq!(f.type_ahead(n, &rows, Some(1), 'B', later(10)), Some(3));
        assert_eq!(f.type_ahead(n, &rows, Some(3), 'g', later(2000)), Some(4));
        assert_eq!(f.type_ahead(n, &rows, Some(4), 'b', later(4000)), Some(1));
        assert_eq!(f.type_ahead(n, &rows, Some(1), 'r', later(4010)), Some(3));
        assert_eq!(f.type_ahead(n, &rows, Some(3), 'z', later(8000)), None);
    }

    #[test]
    fn ctrl_toggles_and_shift_extends() {
        let (doc, n, mut f) = list("<select id=s multiple><option>a<option>b<option disabled>c<option>d</select>");
        let mut click = |i, ctrl, shift| {
            let picked = f.list_click(&doc, n, i, ctrl, shift);
            f.choose(&doc, n, picked.clone());
            picked
        };
        assert_eq!(click(1, false, false), [1]);
        assert_eq!(click(3, true, false), [1, 3]);
        assert_eq!(click(0, false, true), [0, 1, 3]);
        assert_eq!(click(1, true, false), [0, 3]);
        assert_eq!(f.list_arrow(&doc, n, true, false), Some(vec![3]));
        assert_eq!(f.list_arrow(&doc, n, false, true), Some(vec![1, 3]));
        assert_eq!(f.list_arrow(&doc, n, false, true), Some(vec![0, 1, 3]));
    }
}
