//! La regla `@function` (css-mixins-1): como se lee y como se escribe. Evaluarla esta en
//! `function.rs`.

use super::*;
use crate::declaration::parse_function_declaration;

/// Parametros de una funcion como mucho.
const MAX_PARAMETERS: usize = 256;

/// `@function --nombre(...) returns <tipo> { ... }`.
#[derive(Clone, Debug, PartialEq)]
pub struct FunctionRule {
    pub name: Rc<str>,
    pub parameters: Vec<FunctionParameter>,
    pub returns: CssType,
    /// Declaraciones y grupos condicionales.
    pub rules: Vec<CssRule>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FunctionParameter {
    pub name: Rc<str>,
    pub syntax: CssType,
    /// Como se escribio, sin los espacios de fuera.
    pub default: Option<Rc<str>>,
}

/// El tipo de un parametro o del resultado.
#[derive(Clone, Debug, PartialEq)]
pub struct CssType {
    pub syntax: Syntax,
    /// La sintaxis como la escribe el CSSOM; `*` si no tiene.
    pub text: Rc<str>,
}

impl CssType {
    fn any() -> Self {
        Self { syntax: Syntax::default(), text: "*".into() }
    }

    /// `type(a | b)` si tiene alternativas; si no, el componente.
    fn write(&self, out: &mut String) {
        if self.text.contains('|') {
            out.push_str("type(");
            out.push_str(&self.text);
            out.push(')');
        } else {
            out.push_str(&self.text);
        }
    }
}

/// El valor entre llaves que envuelve todo `text`, o `text`.
pub(crate) fn unwrapped(text: &str) -> &str {
    let inner = text.strip_prefix('{').and_then(|t| t.strip_suffix('}'));
    let Some(inner) = inner else { return text };
    // `{a} {b}` no va envuelto en unas llaves.
    let toks = tokenize(text);
    if toks.first().is_some_and(|t| t.close as usize + 1 == toks.len()) { inner.trim() } else { text }
}

/// Un `<css-type>`: un componente de sintaxis o `type(...)`.
fn css_type(p: &mut Parser) -> Option<CssType> {
    if let Some(inner) = p.function("type") {
        let text = inner.rest().trim();
        let syntax = Syntax::parse(text)?;
        let text = if syntax.is_universal() { "*".into() } else { text.split('|').map(str::trim).collect::<Vec<_>>().join(" | ").into() };
        return Some(CssType { syntax, text });
    }
    p.skip_ws();
    let start = p.pos();
    match p.next()? {
        Token::Delim('<') => {
            p.next_raw().filter(|t| matches!(t, Token::Ident(_)))?;
            p.next_raw().filter(|t| **t == Token::Delim('>'))?;
        }
        Token::Ident(_) => {}
        _ => return None,
    }
    if matches!(p.peek_raw(), Some(Token::Delim('+' | '#'))) {
        p.next_raw();
    }
    let toks = p.tokens_from(start);
    let text = p.source().get(toks.first()?.start as usize..toks.last()?.end as usize)?;
    Some(CssType { syntax: Syntax::parse(text)?, text: text.into() })
}

/// Lo que no puede haber en un valor por defecto.
fn breaks_a_value(p: &Parser) -> bool {
    let mut q = p.clone();
    while let Some(t) = q.skip_component() {
        if matches!(t, Token::Semicolon | Token::Delim('!') | Token::ParenClose | Token::SquareClose | Token::CurlyClose) {
            return true;
        }
    }
    p.tokens().iter().any(|t| matches!(t.token, Token::BadString | Token::BadUrl))
}

fn parameter(p: &mut Parser) -> Option<FunctionParameter> {
    let name = p.ident().filter(|n| n.len() > 2 && n.starts_with("--"))?;
    let typed = !matches!(p.peek(), None | Some(Token::Colon));
    let syntax = if typed { css_type(p)? } else { CssType::any() };
    let default = if p.colon() {
        p.skip_ws();
        if breaks_a_value(p) {
            return None;
        }
        let text = p.rest().trim();
        let value = unwrapped(text);
        // Con referencias o palabras globales solo se sabe al calcularlo.
        let toks = tokenize(value);
        let later = toks.iter().any(|t| matches!(&t.token, Token::Function(f) if f.starts_with("--") || f.eq_ignore_ascii_case("var")))
            || ["initial", "inherit"].iter().any(|k| value.eq_ignore_ascii_case(k));
        if !later && !syntax.syntax.is_universal() {
            syntax.syntax.compute(value, &Ctx::parse_time(false, None))?;
        }
        Some(Rc::from(text))
    } else {
        p.finish()?;
        None
    };
    Some(FunctionParameter { name: name.into(), syntax, default })
}

/// El preludio: nombre, parametros y tipo del resultado.
pub(super) fn prelude(p: &mut Parser) -> Option<(Rc<str>, Vec<FunctionParameter>, CssType)> {
    let name: Rc<str> = match p.next()? {
        Token::Function(f) if f.len() > 2 && f.starts_with("--") => (&**f).into(),
        _ => return None,
    };
    let mut inner = p.nested();
    let mut parameters: Vec<FunctionParameter> = Vec::new();
    while !inner.at_end() {
        let mut item = inner.until(|t| *t == Token::Comma);
        inner.comma();
        let parameter = parameter(&mut item)?;
        if parameters.len() == MAX_PARAMETERS || parameters.iter().any(|x| x.name == parameter.name) {
            return None;
        }
        parameters.push(parameter);
    }
    let returns = if p.at_end() {
        CssType::any()
    } else {
        if !p.keyword("returns") {
            return None;
        }
        css_type(p)?
    };
    p.finish()?;
    Some((name, parameters, returns))
}

impl SheetParser<'_> {
    /// El cuerpo de un `@function` o de un grupo condicional suyo: locales, `result` y mas grupos.
    pub(super) fn function_body(&mut self, p: &mut Parser) -> Vec<CssRule> {
        let mut rules = Vec::new();
        let mut pending: Vec<Declaration> = Vec::new();
        let flush = |pending: &mut Vec<Declaration>, rules: &mut Vec<CssRule>| {
            if !pending.is_empty() {
                let block = DeclarationBlock::from_declarations(std::mem::take(pending)).into_function();
                rules.push(CssRule::FunctionDeclarations(block.into()));
            }
        };
        while let Some(first) = p.peek() {
            match first {
                Token::Semicolon => {
                    p.next();
                }
                Token::AtKeyword(name) => {
                    p.next();
                    if let Some(rule) = self.function_group(name, p) {
                        flush(&mut pending, &mut rules);
                        rules.push(rule);
                    }
                }
                _ => {
                    if let Token::Ident(name) = first {
                        let start = p.clone();
                        p.next();
                        if p.colon() && (name.starts_with("--") || name.eq_ignore_ascii_case("result")) {
                            let value = p.until(|t| *t == Token::Semicolon);
                            parse_function_declaration(name, &value, self.opts, &mut pending);
                            continue;
                        }
                        *p = start;
                    }
                    // Otra declaracion o una regla de estilo: se salta entera.
                    p.until(|t| matches!(t, Token::CurlyOpen | Token::Semicolon));
                    if p.next() == Some(&Token::CurlyOpen) {
                        p.nested();
                    }
                }
            }
        }
        flush(&mut pending, &mut rules);
        rules
    }

    fn function_group(&mut self, name: &str, p: &mut Parser) -> Option<CssRule> {
        let mut pre = p.until(|t| matches!(t, Token::CurlyOpen | Token::Semicolon));
        if p.next() != Some(&Token::CurlyOpen) {
            return None;
        }
        let mut block = p.nested();
        if self.depth >= MAX_RULE_DEPTH {
            return None;
        }
        let text: Box<str> = pre.rest().into();
        let name = lower(name);
        let enabled = match &*name {
            "media" | "container" => false,
            "supports" => condition(&mut pre.clone(), self.opts).unwrap_or(false),
            _ => return None,
        };
        let media = (&*name == "media").then(|| MediaList::parse(&mut pre));
        let container = if &*name == "container" { Some(ContainerCondition::parse(&mut pre)?.into()) } else { None };
        self.depth += 1;
        let rules = self.function_body(&mut block);
        self.depth -= 1;
        Some(match (media, container) {
            (Some(media), _) => CssRule::Media { media, rules },
            (_, Some(condition)) => CssRule::Container { condition, rules },
            _ => CssRule::Supports { condition: text, enabled, rules },
        })
    }
}

impl FunctionRule {
    pub(super) fn write(&self, indent: usize, out: &mut String) {
        out.push_str("@function ");
        write_ident(&self.name, out);
        out.push('(');
        for (i, p) in self.parameters.iter().enumerate() {
            out.push_str(if i > 0 { ", " } else { "" });
            write_ident(&p.name, out);
            if &*p.syntax.text != "*" {
                out.push(' ');
                p.syntax.write(out);
            }
            if let Some(d) = &p.default {
                out.push_str(": ");
                out.push_str(&close_open_constructs(d));
            }
        }
        out.push(')');
        if &*self.returns.text != "*" {
            out.push_str(" returns ");
            self.returns.write(out);
        }
        out.push_str(" {");
        for r in &self.rules {
            out.push(' ');
            write_rule(r, indent, out);
        }
        out.push_str(" }");
    }
}
