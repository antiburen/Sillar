//! "Parse a pattern string" y lo que sale de su lista de partes: la expresion regular y el patron
//! canonico (URL Pattern Standard).

use super::tokenizer::{Kind, Token, tokenize};
use super::{IdChar, MAX_PARTS, name_char};
use std::collections::HashSet;

/// Lo que cambia de un componente a otro.
#[derive(Clone, Copy)]
pub(super) struct Options {
    /// Separa los segmentos: `/` en la ruta, `.` en el nombre de host.
    pub delimiter: Option<char>,
    /// Lo que se une solo al grupo que sigue: `/` en la ruta.
    pub prefix: Option<char>,
}

pub(super) const DEFAULT: Options = Options { delimiter: None, prefix: None };
pub(super) const HOSTNAME: Options = Options { delimiter: Some('.'), prefix: None };
pub(super) const PATHNAME: Options = Options { delimiter: Some('/'), prefix: Some('/') };

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Modifier {
    None,
    Optional,
    ZeroOrMore,
    OneOrMore,
}

impl Modifier {
    fn text(self) -> &'static str {
        match self {
            Modifier::None => "",
            Modifier::Optional => "?",
            Modifier::ZeroOrMore => "*",
            Modifier::OneOrMore => "+",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PartKind {
    Fixed,
    Regexp,
    SegmentWildcard,
    FullWildcard,
}

pub(super) struct Part {
    pub kind: PartKind,
    value: String,
    modifier: Modifier,
    name: String,
    prefix: String,
    suffix: String,
}

const FULL_WILDCARD: &str = ".*";

/// Lo que casa un nombre sin expresion propia: todo hasta el separador.
fn segment_wildcard(options: Options) -> String {
    let mut out = String::from("[^");
    if let Some(d) = options.delimiter {
        escape_regexp(d.encode_utf8(&mut [0; 4]), &mut out);
    }
    out.push_str("]+?");
    out
}

/// Pasa el texto fijo a la forma que tendra en una URL.
pub(super) type Encode<'a> = &'a dyn Fn(&str) -> Result<String, String>;

struct Parser<'a> {
    input: &'a [char],
    tokens: Vec<Token>,
    index: usize,
    options: Options,
    encode: Encode<'a>,
    segment: String,
    parts: Vec<Part>,
    names: HashSet<String>,
    pending: String,
    numeric: u32,
}

impl Parser<'_> {
    fn take(&mut self, kind: Kind) -> Option<Token> {
        let token = self.tokens[self.index];
        if token.kind != kind {
            return None;
        }
        self.index += 1;
        Some(token)
    }

    fn require(&mut self, kind: Kind) -> Result<(), String> {
        self.take(kind).map(drop).ok_or_else(|| "Invalid pattern.".to_string())
    }

    fn take_modifier(&mut self) -> Modifier {
        let token = self.take(Kind::OtherModifier).or_else(|| self.take(Kind::Asterisk));
        match token.map(|t| self.input[t.start]) {
            Some('?') => Modifier::Optional,
            Some('*') => Modifier::ZeroOrMore,
            Some('+') => Modifier::OneOrMore,
            _ => Modifier::None,
        }
    }

    /// Una expresion entre parentesis o, si no hay nombre delante, un `*`.
    fn take_matcher(&mut self, named: bool) -> Option<Token> {
        let token = self.take(Kind::Regexp);
        if token.is_none() && !named { self.take(Kind::Asterisk) } else { token }
    }

    fn take_text(&mut self) -> String {
        let mut out = String::new();
        while let Some(t) = self.take(Kind::Char).or_else(|| self.take(Kind::EscapedChar)) {
            out.extend(t.value(self.input));
        }
        out
    }

    fn push(&mut self, part: Part) -> Result<(), String> {
        if self.parts.len() >= MAX_PARTS {
            return Err(format!("Pattern has more than {MAX_PARTS} parts."));
        }
        self.parts.push(part);
        Ok(())
    }

    fn fixed(&mut self, value: String, modifier: Modifier) -> Result<(), String> {
        let (name, prefix, suffix) = Default::default();
        self.push(Part { kind: PartKind::Fixed, value, modifier, name, prefix, suffix })
    }

    /// El texto fijo acumulado pasa a ser una parte.
    fn flush(&mut self) -> Result<(), String> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let value = (self.encode)(&std::mem::take(&mut self.pending))?;
        self.fixed(value, Modifier::None)
    }

    /// "Add a part".
    fn add(&mut self, prefix: String, name: Option<Token>, matcher: Option<Token>, suffix: String, modifier: Modifier) -> Result<(), String> {
        if name.is_none() && matcher.is_none() && modifier == Modifier::None {
            self.pending.push_str(&prefix);
            return Ok(());
        }
        self.flush()?;
        if name.is_none() && matcher.is_none() {
            if prefix.is_empty() {
                return Ok(());
            }
            let value = (self.encode)(&prefix)?;
            return self.fixed(value, modifier);
        }
        let mut value = match matcher {
            None => self.segment.clone(),
            Some(t) if t.kind == Kind::Asterisk => FULL_WILDCARD.to_string(),
            Some(t) => t.value(self.input).iter().collect(),
        };
        let kind = if value == self.segment {
            value.clear();
            PartKind::SegmentWildcard
        } else if value == FULL_WILDCARD {
            value.clear();
            PartKind::FullWildcard
        } else {
            PartKind::Regexp
        };
        let name = match (name, matcher) {
            (Some(t), _) => t.value(self.input).iter().collect(),
            (None, Some(_)) => {
                let n = self.numeric;
                self.numeric += 1;
                n.to_string()
            }
            (None, None) => String::new(),
        };
        if !self.names.insert(name.clone()) {
            return Err(format!("Duplicate group name '{name}'."));
        }
        let prefix = (self.encode)(&prefix)?;
        let suffix = (self.encode)(&suffix)?;
        self.push(Part { kind, value, modifier, name, prefix, suffix })
    }

    fn run(&mut self) -> Result<(), String> {
        while self.index < self.tokens.len() {
            let chr = self.take(Kind::Char);
            let name = self.take(Kind::Name);
            let matcher = self.take_matcher(name.is_some());
            if name.is_some() || matcher.is_some() {
                let mut prefix: String = chr.map(|t| t.value(self.input).iter().collect()).unwrap_or_default();
                if !prefix.is_empty() && prefix.chars().next() != self.options.prefix {
                    self.pending.push_str(&prefix);
                    prefix.clear();
                }
                self.flush()?;
                let modifier = self.take_modifier();
                self.add(prefix, name, matcher, String::new(), modifier)?;
                continue;
            }
            if let Some(t) = chr.or_else(|| self.take(Kind::EscapedChar)) {
                self.pending.extend(t.value(self.input));
                continue;
            }
            if self.take(Kind::Open).is_some() {
                let prefix = self.take_text();
                let name = self.take(Kind::Name);
                let matcher = self.take_matcher(name.is_some());
                let suffix = self.take_text();
                self.require(Kind::Close)?;
                let modifier = self.take_modifier();
                self.add(prefix, name, matcher, suffix, modifier)?;
                continue;
            }
            self.flush()?;
            self.require(Kind::End)?;
        }
        Ok(())
    }
}

pub(super) fn parse(input: &[char], options: Options, encode: Encode<'_>, id: IdChar) -> Result<Vec<Part>, String> {
    let tokens = tokenize(input, true, id)?;
    let segment = segment_wildcard(options);
    let mut p = Parser { input, tokens, index: 0, options, encode, segment, parts: Vec::new(), names: HashSet::new(), pending: String::new(), numeric: 0 };
    p.run()?;
    Ok(p.parts)
}

fn escape_regexp(text: &str, out: &mut String) {
    for c in text.chars() {
        if ".+*?^${}()[]|/\\".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
}

/// "Escape a pattern string".
pub(super) fn escape_pattern(text: &str, out: &mut String) {
    for c in text.chars() {
        if "+*?:{}()\\".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
}

/// La expresion regular de las partes y los nombres de sus grupos, en el orden en que capturan.
pub(super) fn regexp(parts: &[Part], options: Options) -> (String, Vec<String>) {
    let segment = segment_wildcard(options);
    let mut out = String::from("^");
    let mut names = Vec::new();
    for part in parts {
        let modifier = part.modifier.text();
        if part.kind == PartKind::Fixed {
            if part.modifier == Modifier::None {
                escape_regexp(&part.value, &mut out);
            } else {
                out.push_str("(?:");
                escape_regexp(&part.value, &mut out);
                out.push(')');
                out.push_str(modifier);
            }
            continue;
        }
        names.push(part.name.clone());
        let value = match part.kind {
            PartKind::SegmentWildcard => segment.as_str(),
            PartKind::FullWildcard => FULL_WILDCARD,
            _ => part.value.as_str(),
        };
        let once = matches!(part.modifier, Modifier::None | Modifier::Optional);
        if part.prefix.is_empty() && part.suffix.is_empty() {
            if once {
                out.extend(["(", value, ")", modifier]);
            } else {
                out.extend(["((?:", value, ")", modifier, ")"]);
            }
            continue;
        }
        let (mut prefix, mut suffix) = (String::new(), String::new());
        escape_regexp(&part.prefix, &mut prefix);
        escape_regexp(&part.suffix, &mut suffix);
        if once {
            out.extend(["(?:", &prefix, "(", value, ")", &suffix, ")", modifier]);
            continue;
        }
        out.extend(["(?:", &prefix, "((?:", value, ")(?:", &suffix, &prefix, "(?:", value, "))*)", &suffix, ")"]);
        if part.modifier == Modifier::ZeroOrMore {
            out.push('?');
        }
    }
    out.push('$');
    (out, names)
}

/// "Generate a pattern string": la forma canonica que dan los atributos.
pub(super) fn pattern_string(parts: &[Part], options: Options, id: IdChar) -> String {
    let segment = segment_wildcard(options);
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        let previous = i.checked_sub(1).map(|p| &parts[p]);
        let next = parts.get(i + 1);
        let modifier = part.modifier.text();
        if part.kind == PartKind::Fixed {
            if part.modifier == Modifier::None {
                escape_pattern(&part.value, &mut out);
            } else {
                out.push('{');
                escape_pattern(&part.value, &mut out);
                out.extend(["}", modifier]);
            }
            continue;
        }
        let custom = !part.name.starts_with(|c: char| c.is_ascii_digit());
        let mut grouping = !part.suffix.is_empty() || (!part.prefix.is_empty() && part.prefix.chars().next() != options.prefix);
        if !grouping
            && custom
            && part.kind == PartKind::SegmentWildcard
            && part.modifier == Modifier::None
            && let Some(n) = next
            && n.prefix.is_empty()
            && n.suffix.is_empty()
        {
            grouping = if n.kind == PartKind::Fixed {
                n.value.chars().next().is_some_and(|c| name_char(c, false, id))
            } else {
                n.name.starts_with(|c: char| c.is_ascii_digit())
            };
        }
        if !grouping
            && part.prefix.is_empty()
            && let Some(p) = previous
            && p.kind == PartKind::Fixed
            && options.prefix.is_some()
            && p.value.chars().next_back() == options.prefix
        {
            grouping = true;
        }
        if grouping {
            out.push('{');
        }
        escape_pattern(&part.prefix, &mut out);
        if custom {
            out.extend([":", &part.name]);
        }
        match part.kind {
            PartKind::Regexp => out.extend(["(", &part.value, ")"]),
            PartKind::SegmentWildcard if !custom => out.extend(["(", &segment, ")"]),
            PartKind::FullWildcard => {
                let bare =
                    !custom && (previous.is_none_or(|p| p.kind == PartKind::Fixed || p.modifier != Modifier::None) || grouping || !part.prefix.is_empty());
                out.push_str(if bare { "*" } else { "(.*)" });
            }
            _ => {}
        }
        if part.kind == PartKind::SegmentWildcard && custom && part.suffix.chars().next().is_some_and(|c| name_char(c, false, id)) {
            out.push('\\');
        }
        escape_pattern(&part.suffix, &mut out);
        if grouping {
            out.push('}');
        }
        out.push_str(modifier);
    }
    out
}
