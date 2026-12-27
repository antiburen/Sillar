//! El analizador de las secciones. Lee lo que hace falta para convertir teclas en simbolos (codigos, tipos,
//! interpretaciones, simbolos y `modifier_map`) y salta lo demas contando llaves, sin recursion.

use crate::keysym::Sym;
use crate::lexer::{Lexer, Token};
use crate::{Error, mask};
use std::collections::HashMap;

/// Teclas, alias y entradas de `modifier_map`.
const MAX_KEYS: usize = 4096;
/// El mayor codigo de tecla que se admite.
pub const MAX_KEYCODE: u32 = 4095;
const MAX_TYPES: usize = 256;
const MAX_ENTRIES: usize = 64;
const MAX_INTERPRETS: usize = 1024;
const MAX_VMODS: usize = 24;
pub const MAX_GROUPS: usize = 4;
const MAX_LEVELS: usize = 16;

/// Modificadores sin resolver: los reales en los bits 0-7 y los virtuales desde el 8.
pub type Mods = u32;

#[derive(Default)]
pub struct Type {
    pub mods: Mods,
    /// Modificadores y nivel (desde 0).
    pub map: Vec<(Mods, usize)>,
    pub preserve: Vec<(Mods, Mods)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Match {
    // En orden de lo mas concreto a lo menos.
    Exactly,
    AllOf,
    NoneOf,
    AnyOf,
    AnyOfOrNone,
}

#[derive(Clone, Copy)]
pub struct Interpret {
    /// `None`: `Any`.
    pub sym: Option<Sym>,
    pub matching: Match,
    pub mods: u32,
    /// Indice del modificador virtual.
    pub vmod: Option<usize>,
    pub level_one: bool,
    pub repeat: bool,
}

#[derive(Default)]
pub struct Group {
    pub kind: Option<String>,
    pub syms: Vec<Sym>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum OutOfRange {
    #[default]
    Wrap,
    Clamp,
    Redirect(usize),
}

#[derive(Default)]
pub struct Key {
    pub groups: Vec<Group>,
    /// `type= "X"` para todos los grupos.
    pub kind: Option<String>,
    pub vmods: Option<Mods>,
    pub repeat: Option<bool>,
    pub wrap: OutOfRange,
}

pub enum Target<'a> {
    Key(&'a str),
    Sym(Sym),
}

#[derive(Default)]
pub struct Raw<'a> {
    pub codes: HashMap<&'a str, u32>,
    pub aliases: HashMap<&'a str, &'a str>,
    /// Nombre y lo que se le asigna a mano, en orden de declaracion.
    pub vmods: Vec<(&'a str, u32)>,
    pub types: HashMap<&'a str, Type>,
    pub interprets: Vec<Interpret>,
    pub keys: HashMap<&'a str, Key>,
    pub modmap: Vec<(u32, Target<'a>)>,
}

fn number(word: &str) -> Option<u32> {
    match word.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => word.parse().ok(),
    }
}

fn real(name: &str) -> Option<u32> {
    let bit = match name {
        "Shift" => mask::SHIFT,
        "Lock" => mask::LOCK,
        "Control" => mask::CONTROL,
        "Mod1" => mask::MOD1,
        "Mod2" => mask::MOD2,
        "Mod3" => mask::MOD3,
        "Mod4" => mask::MOD4,
        "Mod5" => mask::MOD5,
        _ => return None,
    };
    Some(bit)
}

fn flag(word: &str) -> bool {
    ["true", "yes", "on"].iter().any(|t| word.eq_ignore_ascii_case(t))
}

/// Un simbolo de una lista.
fn symbol(word: &str) -> Sym {
    match number(word) {
        // Un digito es su tecla; un numero mayor, el valor del simbolo.
        Some(n @ 0..=9) => Sym(u32::from(b'0') + n),
        Some(n) if !word.starts_with("0x") => Sym(n),
        _ => Sym::from_name(word).unwrap_or(Sym::OPAQUE),
    }
}

pub struct Parser<'a> {
    lex: Lexer<'a>,
    raw: Raw<'a>,
    /// `interpret.repeat` e `interpret.useModMapMods` de la seccion.
    default_repeat: bool,
    default_level_one: bool,
}

impl<'a> Parser<'a> {
    pub fn parse(text: &'a str) -> Result<Raw<'a>, Error> {
        let mut p = Parser { lex: Lexer::new(text), raw: Raw::default(), default_repeat: false, default_level_one: false };
        if p.lex.word()? != "xkb_keymap" {
            return Err(p.lex.error("no es un mapa XKB"));
        }
        p.open()?;
        let mut seen = 0u8;
        while !p.lex.eat(b'}')? {
            let section = p.lex.word()?;
            p.open()?;
            match section {
                "xkb_keycodes" => {
                    seen |= 1;
                    p.block(Parser::keycode)?;
                }
                "xkb_types" => {
                    seen |= 2;
                    p.block(Parser::type_statement)?;
                }
                "xkb_compatibility" | "xkb_compat" => p.block(Parser::compat)?,
                "xkb_symbols" => {
                    seen |= 4;
                    p.block(Parser::symbols)?;
                }
                _ => {
                    p.skip_group()?;
                }
            }
            p.lex.expect(b';')?;
        }
        if seen != 7 {
            return Err(p.lex.error("faltan secciones"));
        }
        Ok(p.raw)
    }

    /// Nombre opcional y llave.
    fn open(&mut self) -> Result<(), Error> {
        if matches!(self.lex.peek()?, Token::Text(_)) {
            self.lex.next()?;
        }
        self.lex.expect(b'{')
    }

    /// Las frases de un bloque hasta su llave.
    fn block(&mut self, statement: fn(&mut Parser<'a>) -> Result<(), Error>) -> Result<(), Error> {
        while !self.lex.eat(b'}')? {
            statement(self)?;
        }
        Ok(())
    }

    /// Ya abierto un grupo, hasta la llave que lo cierra.
    fn skip_group(&mut self) -> Result<(), Error> {
        let mut depth = 1u32;
        while depth > 0 {
            match self.lex.next()? {
                Token::Punct(b'{' | b'[' | b'(') => depth = depth.saturating_add(1),
                Token::Punct(b'}' | b']' | b')') => depth -= 1,
                Token::End => return Err(self.lex.error("bloque sin cerrar")),
                _ => {}
            }
        }
        Ok(())
    }

    /// Salta hasta el fin de la frase o del elemento (`;`, o `,` si `in_list`), sin consumir la `}` que cierra.
    fn skip_value(&mut self, in_list: bool) -> Result<(), Error> {
        loop {
            match self.lex.peek()? {
                Token::Punct(b'}') => return Ok(()),
                Token::Punct(b';') if !in_list => {
                    self.lex.next()?;
                    return Ok(());
                }
                Token::Punct(b',') if in_list => return Ok(()),
                Token::Punct(b'{' | b'[' | b'(') => {
                    self.lex.next()?;
                    self.skip_group()?;
                }
                Token::Punct(b']' | b')') | Token::End => return Err(self.lex.error("frase sin terminar")),
                _ => {
                    self.lex.next()?;
                }
            }
        }
    }

    fn number(&mut self) -> Result<u32, Error> {
        let word = self.lex.word()?;
        number(word).ok_or_else(|| self.lex.error("se esperaba un numero"))
    }

    fn vmod(&mut self, name: &'a str) -> Result<usize, Error> {
        if let Some(i) = self.raw.vmods.iter().position(|v| v.0 == name) {
            return Ok(i);
        }
        if self.raw.vmods.len() >= MAX_VMODS {
            return Err(self.lex.error("demasiados modificadores virtuales"));
        }
        self.raw.vmods.push((name, 0));
        Ok(self.raw.vmods.len() - 1)
    }

    /// `A+B+C`, `none`, `all` o un numero.
    fn mods(&mut self) -> Result<Mods, Error> {
        let mut all = 0;
        loop {
            let name = self.lex.word()?;
            all |= match real(name) {
                Some(bit) => bit,
                None if name.eq_ignore_ascii_case("none") => 0,
                None if name.eq_ignore_ascii_case("all") => 0xFF,
                None => match number(name) {
                    Some(n) => n & 0xFF,
                    None => 1 << (8 + self.vmod(name)?),
                },
            };
            if !self.lex.eat(b'+')? {
                return Ok(all);
            }
        }
    }

    fn virtual_modifiers(&mut self) -> Result<(), Error> {
        loop {
            let name = self.lex.word()?;
            let i = self.vmod(name)?;
            if self.lex.eat(b'=')? {
                self.raw.vmods[i].1 |= self.mods()? & 0xFF;
            }
            if !self.lex.eat(b',')? {
                return self.lex.expect(b';');
            }
        }
    }

    fn keycode(&mut self) -> Result<(), Error> {
        match self.lex.next()? {
            Token::Key(name) => {
                self.lex.expect(b'=')?;
                let code = self.number()?;
                if code > MAX_KEYCODE || self.raw.codes.len() >= MAX_KEYS {
                    return Err(self.lex.error("codigo de tecla fuera de limites"));
                }
                self.raw.codes.insert(name, code);
                self.lex.expect(b';')
            }
            Token::Word("alias") => {
                let alias = self.lex.key()?;
                self.lex.expect(b'=')?;
                let real = self.lex.key()?;
                if self.raw.aliases.len() >= MAX_KEYS {
                    return Err(self.lex.error("demasiados alias"));
                }
                self.raw.aliases.insert(alias, real);
                self.lex.expect(b';')
            }
            Token::Word(_) => self.skip_value(false),
            _ => Err(self.lex.error("frase desconocida en xkb_keycodes")),
        }
    }

    fn type_statement(&mut self) -> Result<(), Error> {
        match self.lex.word()? {
            "virtual_modifiers" => self.virtual_modifiers(),
            "type" => {
                let Token::Text(name) = self.lex.next()? else { return Err(self.lex.error("un tipo sin nombre")) };
                self.lex.expect(b'{')?;
                let mut kind = Type::default();
                while !self.lex.eat(b'}')? {
                    self.type_field(&mut kind)?;
                }
                if self.raw.types.len() >= MAX_TYPES {
                    return Err(self.lex.error("demasiados tipos"));
                }
                self.raw.types.insert(name, kind);
                self.lex.expect(b';')
            }
            _ => self.skip_value(false),
        }
    }

    fn type_field(&mut self, kind: &mut Type) -> Result<(), Error> {
        let field = self.lex.word()?;
        match field {
            "modifiers" => {
                self.lex.expect(b'=')?;
                kind.mods = self.mods()?;
                self.lex.expect(b';')
            }
            "map" | "preserve" => {
                self.lex.expect(b'[')?;
                let mods = self.mods()?;
                self.lex.expect(b']')?;
                self.lex.expect(b'=')?;
                let used = if field == "map" { kind.map.len() } else { kind.preserve.len() };
                if used >= MAX_ENTRIES {
                    return Err(self.lex.error("demasiadas entradas en un tipo"));
                }
                if field == "map" {
                    let word = self.lex.word()?;
                    let level = number(word.strip_prefix("Level").unwrap_or(word));
                    let level = level.filter(|l| (1..=MAX_LEVELS as u32).contains(l)).ok_or_else(|| self.lex.error("nivel fuera de limites"))?;
                    kind.map.push((mods, level as usize - 1));
                } else {
                    let keep = self.mods()?;
                    kind.preserve.push((mods, keep));
                }
                self.lex.expect(b';')
            }
            _ => self.skip_value(false),
        }
    }

    fn compat(&mut self) -> Result<(), Error> {
        match self.lex.word()? {
            "virtual_modifiers" => self.virtual_modifiers(),
            "interpret" if self.lex.eat(b'.')? => {
                let field = self.lex.word()?;
                self.lex.expect(b'=')?;
                let value = self.lex.word()?;
                match field {
                    "repeat" => self.default_repeat = flag(value),
                    "useModMapMods" | "useModMap" => self.default_level_one = level_one(value),
                    _ => {}
                }
                self.lex.expect(b';')
            }
            "interpret" => self.interpret(),
            // Indicadores y grupos de compatibilidad: no cambian que simbolo sale.
            _ => self.skip_value(false),
        }
    }

    fn interpret(&mut self) -> Result<(), Error> {
        let name = self.lex.word()?;
        let sym = if name.eq_ignore_ascii_case("any") { None } else { Sym::from_name(name) };
        // Un simbolo que no se conoce no puede coincidir con nada: la interpretacion se descarta.
        let known = sym.is_some() || name.eq_ignore_ascii_case("any");
        let (mut matching, mut mods) = (Match::AnyOfOrNone, 0xFF);
        if self.lex.eat(b'+')? {
            let word = self.lex.word()?;
            let predicate = match word {
                "NoneOf" => Some(Match::NoneOf),
                "AnyOfOrNone" => Some(Match::AnyOfOrNone),
                "AnyOf" => Some(Match::AnyOf),
                "AllOf" => Some(Match::AllOf),
                "Exactly" => Some(Match::Exactly),
                _ => None,
            };
            match predicate {
                Some(p) => {
                    self.lex.expect(b'(')?;
                    (matching, mods) = (p, self.mods()? & 0xFF);
                    self.lex.expect(b')')?;
                }
                // `+Shift` a secas es exactamente eso.
                None => {
                    matching = Match::Exactly;
                    mods = real(word).unwrap_or(0);
                    while self.lex.eat(b'+')? {
                        mods |= self.mods()? & 0xFF;
                    }
                }
            }
        }
        self.lex.expect(b'{')?;
        let mut new = Interpret { sym, matching, mods, vmod: None, level_one: self.default_level_one, repeat: self.default_repeat };
        while !self.lex.eat(b'}')? {
            let field = self.lex.word()?;
            match field {
                "virtualModifier" | "virtualMod" => {
                    self.lex.expect(b'=')?;
                    let name = self.lex.word()?;
                    new.vmod = Some(self.vmod(name)?);
                    self.lex.expect(b';')?;
                }
                "useModMapMods" | "useModMap" => {
                    self.lex.expect(b'=')?;
                    new.level_one = level_one(self.lex.word()?);
                    self.lex.expect(b';')?;
                }
                "repeat" => {
                    self.lex.expect(b'=')?;
                    new.repeat = flag(self.lex.word()?);
                    self.lex.expect(b';')?;
                }
                // Las acciones las aplica el compositor, que manda ya los modificadores resultantes.
                _ => self.skip_value(false)?,
            }
        }
        if self.raw.interprets.len() >= MAX_INTERPRETS {
            return Err(self.lex.error("demasiadas interpretaciones"));
        }
        if known {
            self.raw.interprets.push(new);
        }
        self.lex.expect(b';')
    }

    fn symbols(&mut self) -> Result<(), Error> {
        match self.lex.word()? {
            "key" => {
                let name = self.lex.key()?;
                self.lex.expect(b'{')?;
                let mut key = Key::default();
                let mut implicit = 0;
                loop {
                    if self.lex.eat(b'}')? {
                        break;
                    }
                    self.key_item(&mut key, &mut implicit)?;
                    if !self.lex.eat(b',')? {
                        self.lex.expect(b'}')?;
                        break;
                    }
                }
                if self.raw.keys.len() >= MAX_KEYS {
                    return Err(self.lex.error("demasiadas teclas"));
                }
                self.raw.keys.insert(name, key);
                self.lex.expect(b';')
            }
            "modifier_map" | "modmap" | "mod_map" => {
                let name = self.lex.word()?;
                let bit = real(name);
                self.lex.expect(b'{')?;
                loop {
                    let target = match self.lex.next()? {
                        Token::Punct(b'}') => break,
                        Token::Punct(b',') => continue,
                        Token::Key(k) => Target::Key(k),
                        Token::Word(w) => Target::Sym(symbol(w)),
                        _ => return Err(self.lex.error("modifier_map mal formado")),
                    };
                    if self.raw.modmap.len() >= MAX_KEYS {
                        return Err(self.lex.error("modifier_map demasiado largo"));
                    }
                    if let Some(bit) = bit {
                        self.raw.modmap.push((bit, target));
                    }
                }
                self.lex.expect(b';')
            }
            _ => self.skip_value(false),
        }
    }

    /// `[Group2]` o `[2]`, desde 0.
    fn group_index(&mut self) -> Result<usize, Error> {
        self.lex.expect(b'[')?;
        let word = self.lex.word()?;
        let digits = word.strip_prefix("Group").or_else(|| word.strip_prefix("group")).unwrap_or(word);
        let index = number(digits).filter(|i| (1..=32).contains(i)).ok_or_else(|| self.lex.error("grupo fuera de limites"))?;
        self.lex.expect(b']')?;
        Ok(index as usize - 1)
    }

    /// `[ a, b, {c, d} ]`, ya sin el primer corchete.
    fn symbol_list(&mut self) -> Result<Vec<Sym>, Error> {
        let mut out = Vec::new();
        loop {
            let sym = match self.lex.next()? {
                Token::Punct(b']') => return Ok(out),
                Token::Punct(b',') => continue,
                Token::Word(w) => symbol(w),
                // Varios simbolos en una tecla: no se escribe ninguno.
                Token::Punct(b'{') => {
                    self.skip_group()?;
                    Sym::NONE
                }
                _ => return Err(self.lex.error("lista de simbolos mal formada")),
            };
            if out.len() >= MAX_LEVELS {
                return Err(self.lex.error("demasiados niveles"));
            }
            out.push(sym);
        }
    }

    /// El grupo `index` de la tecla; `None` si pasa de los que se atienden.
    fn group(key: &mut Key, index: usize) -> Option<&mut Group> {
        if index >= MAX_GROUPS {
            return None;
        }
        if key.groups.len() <= index {
            key.groups.resize_with(index + 1, Group::default);
        }
        key.groups.get_mut(index)
    }

    fn key_item(&mut self, key: &mut Key, implicit: &mut usize) -> Result<(), Error> {
        if self.lex.eat(b'[')? {
            let syms = self.symbol_list()?;
            if let Some(g) = Self::group(key, *implicit) {
                g.syms = syms;
            }
            *implicit += 1;
            return Ok(());
        }
        let field = self.lex.word()?;
        let index = if self.lex.peek()? == Token::Punct(b'[') { Some(self.group_index()?) } else { None };
        if !self.lex.eat(b'=')? {
            match field {
                "groupsClamp" | "clampGroups" => key.wrap = OutOfRange::Clamp,
                "groupsWrap" | "wrapGroups" => key.wrap = OutOfRange::Wrap,
                _ => {}
            }
            return Ok(());
        }
        match field {
            "symbols" => {
                self.lex.expect(b'[')?;
                let syms = self.symbol_list()?;
                if let Some(g) = Self::group(key, index.unwrap_or(0)) {
                    g.syms = syms;
                }
            }
            "type" => {
                let Token::Text(name) = self.lex.next()? else { return Err(self.lex.error("un tipo sin nombre")) };
                match index {
                    Some(i) => {
                        if let Some(g) = Self::group(key, i) {
                            g.kind = Some(name.to_string());
                        }
                    }
                    None => key.kind = Some(name.to_string()),
                }
            }
            "virtualMods" | "virtualModifiers" | "vmods" => key.vmods = Some(self.mods()?),
            "repeat" | "repeats" | "repeating" => {
                let value = self.lex.word()?;
                // `default` deja que lo digan las interpretaciones.
                if !value.eq_ignore_ascii_case("default") {
                    key.repeat = Some(flag(value));
                }
            }
            "groupsRedirect" | "redirectGroups" => {
                let word = self.lex.word()?;
                let n = number(word.strip_prefix("Group").unwrap_or(word)).unwrap_or(1);
                key.wrap = OutOfRange::Redirect(n.saturating_sub(1) as usize);
            }
            "groupsClamp" | "clampGroups" => {
                if flag(self.lex.word()?) {
                    key.wrap = OutOfRange::Clamp;
                }
            }
            _ => self.skip_value(true)?,
        }
        Ok(())
    }
}

fn level_one(value: &str) -> bool {
    ["level1", "levelone"].iter().any(|v| value.eq_ignore_ascii_case(v))
}
