//! "Tokenize a pattern string" (URL Pattern Standard): trocea un patron en una sola pasada.

use super::{IdChar, name_char};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Open,
    Close,
    Regexp,
    Name,
    Char,
    EscapedChar,
    OtherModifier,
    Asterisk,
    End,
    InvalidChar,
}

/// Una pieza: donde empieza en el patron y que tramo es su valor.
#[derive(Clone, Copy, Debug)]
pub(super) struct Token {
    pub kind: Kind,
    pub index: usize,
    pub start: usize,
    pub len: usize,
}

impl Token {
    pub fn value<'a>(&self, input: &'a [char]) -> &'a [char] {
        &input[self.start..self.start + self.len]
    }
}

/// Las piezas de `input`. Con `strict` un error lo rechaza; sin el (el patron de una URL entera)
/// queda como pieza [`Kind::InvalidChar`].
///
/// Es lineal: la busqueda del cierre de un `(` se corta en el primer `(` que podria empezar otra.
pub(super) fn tokenize(input: &[char], strict: bool, id: IdChar) -> Result<Vec<Token>, String> {
    let n = input.len();
    let mut out: Vec<Token> = Vec::new();
    let mut index = 0;
    while index < n {
        let next = index + 1;
        // La pieza que empieza aqui: que es, que tramo es su valor y donde sigue la siguiente.
        let (kind, start, end, after) = match input[index] {
            '*' => (Kind::Asterisk, index, next, next),
            '+' | '?' => (Kind::OtherModifier, index, next, next),
            '\\' if next == n => (Kind::InvalidChar, index, next, next),
            '\\' => (Kind::EscapedChar, next, next + 1, next + 1),
            '{' => (Kind::Open, index, next, next),
            '}' => (Kind::Close, index, next, next),
            ':' => {
                let mut end = next;
                while end < n && name_char(input[end], end == next, id) {
                    end += 1;
                }
                if end == next { (Kind::InvalidChar, index, next, next) } else { (Kind::Name, next, end, end) }
            }
            '(' => match regexp_end(input, next) {
                Some(end) if end > next + 1 => (Kind::Regexp, next, end - 1, end),
                _ => (Kind::InvalidChar, index, next, next),
            },
            _ => (Kind::Char, index, next, next),
        };
        if kind == Kind::InvalidChar && strict {
            return Err("Invalid pattern.".to_string());
        }
        out.push(Token { kind, index, start, len: end - start });
        index = after;
    }
    out.push(Token { kind: Kind::End, index: n, start: n, len: 0 });
    Ok(out)
}

/// La posicion siguiente al `)` que cierra la expresion que empieza en `start`, o `None` si no es
/// valida: solo ASCII, sin `?` al principio y sin grupos que capturen.
fn regexp_end(input: &[char], start: usize) -> Option<usize> {
    let mut depth = 1u32;
    let mut pos = start;
    while pos < input.len() {
        let c = input[pos];
        if !c.is_ascii() || (pos == start && c == '?') {
            return None;
        }
        match c {
            '\\' => {
                if !input.get(pos + 1)?.is_ascii() {
                    return None;
                }
                pos += 2;
                continue;
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(pos + 1);
                }
            }
            '(' => {
                depth += 1;
                if input.get(pos + 1) != Some(&'?') {
                    return None;
                }
            }
            _ => {}
        }
        pos += 1;
    }
    None
}
