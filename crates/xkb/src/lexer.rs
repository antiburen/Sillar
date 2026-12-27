//! Las piezas del formato de texto: palabras (y numeros), cadenas, nombres de tecla `<...>` y signos.

use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token<'a> {
    Word(&'a str),
    /// El contenido, con los escapes sin deshacer: solo son nombres.
    Text(&'a str),
    Key(&'a str),
    Punct(u8),
    End,
}

pub struct Lexer<'a> {
    text: &'a str,
    at: usize,
    line: u32,
    peeked: Option<Token<'a>>,
}

impl<'a> Lexer<'a> {
    pub fn new(text: &'a str) -> Lexer<'a> {
        Lexer { text, at: 0, line: 1, peeked: None }
    }

    pub fn error(&self, what: &'static str) -> Error {
        Error { line: self.line, what }
    }

    pub fn peek(&mut self) -> Result<Token<'a>, Error> {
        if self.peeked.is_none() {
            self.peeked = Some(self.scan()?);
        }
        Ok(self.peeked.unwrap_or(Token::End))
    }

    pub fn next(&mut self) -> Result<Token<'a>, Error> {
        match self.peeked.take() {
            Some(token) => Ok(token),
            None => self.scan(),
        }
    }

    /// Consume el signo si es el que viene.
    pub fn eat(&mut self, punct: u8) -> Result<bool, Error> {
        let yes = self.peek()? == Token::Punct(punct);
        if yes {
            self.peeked = None;
        }
        Ok(yes)
    }

    pub fn expect(&mut self, punct: u8) -> Result<(), Error> {
        if self.eat(punct)? { Ok(()) } else { Err(self.error("falta un signo")) }
    }

    pub fn word(&mut self) -> Result<&'a str, Error> {
        match self.next()? {
            Token::Word(w) => Ok(w),
            _ => Err(self.error("se esperaba una palabra")),
        }
    }

    pub fn key(&mut self) -> Result<&'a str, Error> {
        match self.next()? {
            Token::Key(k) => Ok(k),
            _ => Err(self.error("se esperaba una tecla")),
        }
    }

    fn scan(&mut self) -> Result<Token<'a>, Error> {
        let bytes = self.text.as_bytes();
        // Blancos y comentarios.
        loop {
            match bytes.get(self.at) {
                Some(b'\n') => {
                    self.line = self.line.saturating_add(1);
                    self.at += 1;
                }
                Some(b) if b.is_ascii_whitespace() => self.at += 1,
                Some(b'#') => self.skip_line(),
                Some(b'/') if bytes.get(self.at + 1) == Some(&b'/') => self.skip_line(),
                _ => break,
            }
        }
        let Some(&first) = bytes.get(self.at) else { return Ok(Token::End) };
        let start = self.at;
        self.at += 1;
        let word = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_';
        match first {
            b'"' => loop {
                match bytes.get(self.at) {
                    Some(b'"') => {
                        self.at += 1;
                        return Ok(Token::Text(&self.text[start + 1..self.at - 1]));
                    }
                    Some(b'\\') => self.at = (self.at + 2).min(bytes.len()),
                    Some(b'\n') | None => return Err(self.error("cadena sin cerrar")),
                    Some(_) => self.at += 1,
                }
            },
            b'<' => {
                while bytes.get(self.at).is_some_and(|b| b.is_ascii_graphic() && *b != b'>') {
                    self.at += 1;
                }
                if bytes.get(self.at) != Some(&b'>') || self.at - start > 33 {
                    return Err(self.error("nombre de tecla mal formado"));
                }
                self.at += 1;
                Ok(Token::Key(&self.text[start + 1..self.at - 1]))
            }
            b if word(&b) => {
                while bytes.get(self.at).is_some_and(word) {
                    self.at += 1;
                }
                Ok(Token::Word(&self.text[start..self.at]))
            }
            b if b.is_ascii_punctuation() => Ok(Token::Punct(b)),
            _ => Err(self.error("caracter inesperado")),
        }
    }

    fn skip_line(&mut self) {
        let rest = &self.text.as_bytes()[self.at..];
        self.at += rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
    }
}
