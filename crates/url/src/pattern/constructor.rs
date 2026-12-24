//! "Parse a constructor string" (URL Pattern Standard): parte el patron de una URL entera en los
//! patrones de sus componentes. Es una pasada sobre sus piezas, sin vuelta atras mas que al
//! principio del componente en curso.

use super::tokenizer::{Kind, Token, tokenize};
use super::{HASH, HOSTNAME, IdChar, PASSWORD, PATHNAME, PORT, PROTOCOL, SEARCH, USERNAME};

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Init,
    Protocol,
    Authority,
    Username,
    Password,
    Hostname,
    Port,
    Pathname,
    Search,
    Hash,
    Done,
}

impl State {
    fn component(self) -> Option<usize> {
        Some(match self {
            State::Protocol => PROTOCOL,
            State::Username => USERNAME,
            State::Password => PASSWORD,
            State::Hostname => HOSTNAME,
            State::Port => PORT,
            State::Pathname => PATHNAME,
            State::Search => SEARCH,
            State::Hash => HASH,
            State::Init | State::Authority | State::Done => return None,
        })
    }
}

struct Parser<'a> {
    input: &'a [char],
    tokens: Vec<Token>,
    result: [Option<String>; 8],
    component_start: usize,
    index: usize,
    increment: usize,
    groups: u32,
    brackets: i32,
    special: bool,
    state: State,
}

impl Parser<'_> {
    /// La pieza `i`, o la ultima (la del final) si se pasa.
    fn token(&self, i: usize) -> Token {
        self.tokens[i.min(self.tokens.len() - 1)]
    }

    fn is_char(&self, i: usize, c: char) -> bool {
        let t = self.token(i);
        matches!(t.kind, Kind::Char | Kind::EscapedChar | Kind::InvalidChar) && t.value(self.input) == [c]
    }

    fn at(&self, c: char) -> bool {
        self.is_char(self.index, c)
    }

    /// Un `?` empieza la consulta salvo que sea el modificador de lo que tiene delante.
    fn at_search(&self) -> bool {
        if self.at('?') {
            return true;
        }
        if self.token(self.index).value(self.input) != ['?'] {
            return false;
        }
        self.index == 0 || !matches!(self.token(self.index - 1).kind, Kind::Name | Kind::Regexp | Kind::Close | Kind::Asterisk)
    }

    fn rewind(&mut self) {
        self.index = self.component_start;
        self.increment = 0;
    }

    fn component_string(&self) -> String {
        let start = self.token(self.component_start).index;
        self.input[start..self.token(self.index).index].iter().collect()
    }

    fn change(&mut self, new: State, skip: usize) {
        if let Some(i) = self.state.component() {
            self.result[i] = Some(self.component_string());
        }
        if self.state != State::Init && new != State::Done {
            use State::*;
            let old = self.state;
            let before_host = matches!(old, Protocol | Authority | Username | Password);
            if before_host && matches!(new, Port | Pathname | Search | Hash) {
                self.result[HOSTNAME].get_or_insert_default();
            }
            if (before_host || matches!(old, Hostname | Port)) && matches!(new, Search | Hash) {
                let special = self.special;
                self.result[PATHNAME].get_or_insert_with(|| if special { "/".to_string() } else { String::new() });
            }
            if (before_host || matches!(old, Hostname | Port | Pathname)) && new == Hash {
                self.result[SEARCH].get_or_insert_default();
            }
        }
        self.state = new;
        self.index += skip;
        self.component_start = self.index;
        self.increment = 0;
    }

    fn run<E>(&mut self, special: &mut dyn FnMut(&str) -> Result<bool, E>) -> Result<(), E> {
        while self.index < self.tokens.len() {
            self.increment = 1;
            let kind = self.tokens[self.index].kind;
            if kind == Kind::End {
                match self.state {
                    State::Init => {
                        self.rewind();
                        if self.at('#') {
                            self.change(State::Hash, 1);
                        } else if self.at_search() {
                            self.change(State::Search, 1);
                        } else {
                            self.change(State::Pathname, 0);
                        }
                    }
                    State::Authority => {
                        self.rewind();
                        self.state = State::Hostname;
                    }
                    _ => {
                        self.change(State::Done, 0);
                        break;
                    }
                }
                self.index += self.increment;
                continue;
            }
            if kind == Kind::Open {
                self.groups += 1;
                self.index += self.increment;
                continue;
            }
            if self.groups > 0 {
                if kind == Kind::Close {
                    self.groups -= 1;
                } else {
                    self.index += self.increment;
                    continue;
                }
            }
            match self.state {
                State::Init => {
                    if self.at(':') {
                        self.rewind();
                        self.state = State::Protocol;
                    }
                }
                State::Protocol => {
                    if self.at(':') {
                        self.special = special(&self.component_string())?;
                        if self.is_char(self.index + 1, '/') && self.is_char(self.index + 2, '/') {
                            self.change(State::Authority, 3);
                        } else {
                            let next = if self.special { State::Authority } else { State::Pathname };
                            self.change(next, 1);
                        }
                    }
                }
                State::Authority => {
                    if self.at('@') {
                        self.rewind();
                        self.state = State::Username;
                    } else if self.at('/') || self.at_search() || self.at('#') {
                        self.rewind();
                        self.state = State::Hostname;
                    }
                }
                State::Username => {
                    if self.at(':') {
                        self.change(State::Password, 1);
                    } else if self.at('@') {
                        self.change(State::Hostname, 1);
                    }
                }
                State::Password => {
                    if self.at('@') {
                        self.change(State::Hostname, 1);
                    }
                }
                State::Hostname => {
                    if self.at('[') {
                        self.brackets += 1;
                    } else if self.at(']') {
                        self.brackets -= 1;
                    } else if self.at(':') && self.brackets == 0 {
                        self.change(State::Port, 1);
                    } else if self.at('/') {
                        self.change(State::Pathname, 0);
                    } else if self.at_search() {
                        self.change(State::Search, 1);
                    } else if self.at('#') {
                        self.change(State::Hash, 1);
                    }
                }
                State::Port => {
                    if self.at('/') {
                        self.change(State::Pathname, 0);
                    } else if self.at_search() {
                        self.change(State::Search, 1);
                    } else if self.at('#') {
                        self.change(State::Hash, 1);
                    }
                }
                State::Pathname => {
                    if self.at_search() {
                        self.change(State::Search, 1);
                    } else if self.at('#') {
                        self.change(State::Hash, 1);
                    }
                }
                State::Search => {
                    if self.at('#') {
                        self.change(State::Hash, 1);
                    }
                }
                State::Hash | State::Done => {}
            }
            self.index += self.increment;
        }
        if self.result[HOSTNAME].is_some() {
            self.result[PORT].get_or_insert_default();
        }
        Ok(())
    }
}

/// Los patrones que da `input`; `special` dice si el de su protocolo casa con un esquema especial.
pub(super) fn parse<E>(input: &[char], id: IdChar, special: &mut dyn FnMut(&str) -> Result<bool, E>) -> Result<[Option<String>; 8], E>
where
    E: From<String>,
{
    let tokens = tokenize(input, false, id)?;
    let mut p = Parser {
        input,
        tokens,
        result: Default::default(),
        component_start: 0,
        index: 0,
        increment: 1,
        groups: 0,
        brackets: 0,
        special: false,
        state: State::Init,
    };
    p.run(special)?;
    Ok(p.result)
}
