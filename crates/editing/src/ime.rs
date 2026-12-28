//! Lo que el metodo de entrada puede saber de lo que tiene el teclado, y lo que pide borrar.

use crate::editable::editing_host;
use crate::forms::{Forms, Kind};
use crate::point::{Point, byte_of};
use crate::selection::Selection;
use sillar_css::StyleEngine;
use sillar_css::values::TextSecurity;
use sillar_dom::{Document, NodeId};

/// Texto de alrededor que se da como mucho, en bytes: el tope de text-input-v3.
const MAX_AROUND: usize = 4000;

/// Texto junto al cursor, con este y el otro extremo de la seleccion en bytes.
pub type Around = (String, usize, usize);

/// Que se escribe en un campo, con los numeros de `content_purpose` de text-input-v3.
pub mod purpose {
    pub const NORMAL: u8 = 0;
    pub const DIGITS: u8 = 2;
    pub const NUMBER: u8 = 3;
    pub const PHONE: u8 = 4;
    pub const URL: u8 = 5;
    pub const EMAIL: u8 = 6;
}

/// Lo que se le puede contar al metodo de entrada de lo que tiene el teclado.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    pub password: bool,
    /// Uno de [`purpose`].
    pub purpose: u8,
    /// Lo que rodea al cursor; nunca de una contrasena.
    pub around: Option<Around>,
}

/// Lo que la pagina dice que se escribe en `n`: `inputmode` (del campo o del editable) y, si no dice
/// ninguno de los conocidos, el `type` del campo.
fn purpose_of(doc: &Document, n: NodeId) -> u8 {
    let field = |n| doc.element(n).is_some_and(|e| e.is_html("input") || e.is_html("textarea"));
    let n = if field(n) { n } else { editing_host(doc, n).unwrap_or(n) };
    let lower = |name| doc.attr(n, name).map(str::to_ascii_lowercase);
    match lower("inputmode").as_deref() {
        Some("email") => purpose::EMAIL,
        Some("tel") => purpose::PHONE,
        Some("url") => purpose::URL,
        Some("numeric") => purpose::DIGITS,
        Some("decimal") => purpose::NUMBER,
        Some("text" | "search" | "none") => purpose::NORMAL,
        _ => match lower("type").filter(|_| doc.element(n).is_some_and(|e| e.is_html("input"))).as_deref() {
            Some("email") => purpose::EMAIL,
            Some("tel") => purpose::PHONE,
            Some("url") => purpose::URL,
            Some("number") => purpose::NUMBER,
            _ => purpose::NORMAL,
        },
    }
}

/// Lo escrito en `n` (un campo, el nodo donde esta el cursor o quien tiene `editContext`) es una
/// contrasena: un campo que lo es o lo ha sido (como en [`Forms::was_password`], aunque la pagina
/// lo muestre ahora como texto), o texto tapado con `-webkit-text-security`.
fn secret(doc: &Document, styles: &StyleEngine, forms: &Forms, n: NodeId) -> bool {
    // Un texto no tiene estilo propio: el de quien lo pinta, que lo hereda.
    let style = std::iter::successors(Some(n), |a| doc.flat_parent(*a)).find_map(|a| styles.style(a));
    forms.was_password(n) || style.is_some_and(|s| s.rare.webkit_text_security != TextSecurity::None)
}

/// Si lo escrito en `n` es una contrasena y, si no, que es y lo que rodea al cursor: de un campo, su
/// texto; de un editable, el del nodo de texto donde esta entera la seleccion `at`.
pub fn about(doc: &Document, styles: &StyleEngine, forms: &Forms, n: NodeId, at: Option<Selection>) -> About {
    if secret(doc, styles, forms, n) {
        return About { password: true, ..About::default() };
    }
    let around = match forms.get(n).filter(|c| Kind::is_text(c.kind)) {
        Some(c) => {
            let (text, cursor, anchor) = c.edit.surrounding();
            window(&text, cursor, anchor)
        }
        None => at.and_then(|s| {
            let t = in_one_node(doc, &s).filter(|_| s.focus.node == n)?;
            window(t, byte_of(t, s.focus.offset), byte_of(t, s.anchor.offset))
        }),
    };
    About { password: false, purpose: purpose_of(doc, n), around }
}

fn in_one_node<'a>(doc: &'a Document, s: &Selection) -> Option<&'a str> {
    doc.get(s.focus.node).and_then(|n| n.as_text()).filter(|_| s.anchor.node == s.focus.node)
}

/// De un texto largo, lo que rodea a la seleccion. `None` si ella sola no cabe.
fn window(text: &str, cursor: usize, anchor: usize) -> Option<Around> {
    let (low, high) = (cursor.min(anchor), cursor.max(anchor));
    if !text.is_char_boundary(low) || !text.is_char_boundary(high) {
        return None;
    }
    let spare = MAX_AROUND.checked_sub(high - low)?;
    let mut start = low.saturating_sub((spare / 2).max(spare.saturating_sub(text.len() - high)));
    while !text.is_char_boundary(start) {
        start += 1;
    }
    let mut end = text.len().min(start + MAX_AROUND);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Some((text[start..end].to_string(), cursor - start, anchor - start))
}

/// En un editable, el tramo de `bytes` antes (o despues) de la seleccion `s`, dentro de su nodo de
/// texto, y donde queda la seleccion una vez quitado.
pub fn beside(doc: &Document, s: Selection, bytes: usize, before: bool) -> Option<((Point, Point), Selection)> {
    let t = in_one_node(doc, &s)?;
    let (a, b) = (byte_of(t, s.anchor.offset), byte_of(t, s.focus.offset));
    let (from, to) = if before { (a.min(b).checked_sub(bytes)?, a.min(b)) } else { (a.max(b), a.max(b).checked_add(bytes)?) };
    let gone = t.get(from..to).filter(|g| !g.is_empty())?.encode_utf16().count() as u32;
    let moved = |p: Point| Point::new(p.node, if before { p.offset.saturating_sub(gone) } else { p.offset });
    let range = (Point::text(doc, s.focus.node, from), Point::text(doc, s.focus.node, to));
    Some((range, Selection { anchor: moved(s.anchor), focus: moved(s.focus) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::TextEdit;

    #[test]
    fn a_long_text_keeps_what_is_around_the_selection() {
        let text = "\u{f1}".repeat(5000);
        for (cursor, anchor) in [(0, 0), (10_000, 10_000), (5000, 5000), (5000, 5100), (5100, 5000), (2, 9998)] {
            let Some((t, c, a)) = window(&text, cursor, anchor) else {
                assert!(cursor.abs_diff(anchor) > MAX_AROUND);
                continue;
            };
            assert!(t.len() <= MAX_AROUND && t.len() >= MAX_AROUND - 2, "{}", t.len());
            assert!(t.is_char_boundary(c) && t.is_char_boundary(a));
            assert_eq!(a as isize - c as isize, anchor as isize - cursor as isize);
        }
        assert_eq!(window("corto", 4, 2), Some(("corto".into(), 4, 2)));
        assert_eq!(window("\u{f1}", 1, 0), None);
    }

    #[test]
    fn a_composition_is_not_part_of_what_surrounds_the_cursor() {
        let mut e = TextEdit::new("ab".into());
        e.move_to(1, false);
        e.set_preedit("ka", None);
        assert_eq!(e.surrounding(), ("ab".into(), 1, 1));
    }

    #[test]
    fn deleting_beside_the_selection_keeps_it() {
        let mut e = TextEdit::new("a\u{f1}oXYb\u{f1}z".into());
        e.select(4..6);
        // Partiendo un caracter, o mas de lo que hay.
        for (bytes, before) in [(2, true), (5, true), (2, false), (5, false), (usize::MAX, true), (usize::MAX, false), (0, true)] {
            assert!(!e.delete_beside(bytes, before), "{bytes} {before}");
        }
        assert!(e.delete_beside(1, false) && e.delete_beside(3, true));
        assert_eq!((e.text(), e.selected()), ("aXY\u{f1}z", "XY"));
        assert!(e.undo() && e.undo());
        assert_eq!(e.text(), "a\u{f1}oXYb\u{f1}z");
    }
}
