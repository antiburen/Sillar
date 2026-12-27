//! Lo que `typedom.js` pide al motor: saber si una propiedad existe, analizar un valor como el CSSOM,
//! partir un texto en sus piezas y leer el estilo computado.

use sillar_css::{DeclarationBlock, LonghandId, ParseOptions, PropertyId};
use sillar_css_syntax::token::{self, Tok, Token};
use sillar_css_syntax::util::write_ident;
use sillar_dom::Namespace;
use sillar_js::{CallInfo, HostResult, Rooted, Runtime, Value};
use sillar_webapi_core::bind::{array, define_native, to_num, to_str};
use sillar_webapi_core::cx::{Cx, Res};
use std::rc::Rc;

/// Largo maximo de un texto que se analiza, profundidad y piezas.
const MAX_TEXT: usize = 64 << 10;
const MAX_DEPTH: usize = 32;
const MAX_NODES: usize = 4096;

type Native = fn(&Rc<Cx>, &mut Runtime, &CallInfo) -> HostResult;

/// El objeto de primitivas que recibe el guion.
pub(crate) fn object(cx: &Rc<Cx>, rt: &mut Runtime) -> HostResult {
    const LIST: &[(&str, u32, Native)] = &[
        ("property", 1, property),
        ("canonical", 2, canonical),
        ("tree", 1, tree),
        ("unparsed", 1, unparsed),
        ("computed", 2, computed),
        ("kind", 1, kind),
        ("matrix", 1, matrix),
        ("make", 1, make),
        ("number", 1, |cx, rt, c| {
            let v = to_num(cx, rt, c.arg(0))?;
            Ok(rt.string(&number_text(v))?)
        }),
        ("ident", 1, |cx, rt, c| {
            let s = text_of(cx, rt, c.arg(0))?.unwrap_or_default();
            let mut out = String::new();
            write_ident(&s, &mut out);
            Ok(rt.string(&out)?)
        }),
    ];
    let n = rt.object();
    let keep = rt.root(n);
    for &(name, arity, f) in LIST {
        let c = cx.clone();
        let v = rt.new_function(name, arity, move |rt, call| f(&c, rt, call));
        define_native(cx, rt, n, name, v, false)?;
    }
    drop(keep);
    Ok(n)
}

/// `kind(elemento)`: 1 si es HTML, 2 SVG, 3 MathML, 4 de otro espacio de nombres y 0 si no es un
/// elemento.
fn kind(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let kind = element_of(cx, rt, call.arg(0)).and_then(|n| {
        cx.doc().element(n).map(|e| match e.namespace {
            Namespace::Html => 1,
            Namespace::Svg => 2,
            Namespace::MathMl => 3,
            Namespace::Other => 4,
        })
    });
    Ok(Value::number(f64::from(kind.unwrap_or(0))))
}

/// `matrix(objeto)`: `[interfaz, numeros...]` de un punto o una matriz de esta ventana (lo escribe
/// `matrix.rs`, sin pasar por sus lectores), o `null`.
fn matrix(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let (v, read) = (call.arg(0), cx.misc(rt, "domRead"));
    if !v.is_object() || !read.is_object() {
        return Ok(Value::NULL);
    }
    let found = rt.call_raw(read, Value::UNDEFINED, &[v])?;
    Ok(if found.is_object() { found } else { Value::NULL })
}

/// `make(numeros)`: la `DOMMatrix` de 6 numeros (plana) o de 16.
fn make(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let make = cx.misc(rt, "domMake");
    // El tipo 4 de `domRead` y `domMake`: una `DOMMatrix`, que se puede cambiar.
    rt.call_raw(make, Value::UNDEFINED, &[Value::number(4.0), call.arg(0)])
}

/// El texto del argumento, o `None` si es demasiado largo para analizarlo.
fn text_of(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<Option<String>> {
    let s = to_str(cx, rt, v)?;
    Ok((s.len() <= MAX_TEXT).then(|| s.to_string()))
}

/// `property(nombre)`: `[1 | 2 | 3, nombre]` (propiedad, abreviatura o variable), o `null`.
fn property(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let Some(name) = text_of(cx, rt, call.arg(0))? else { return Ok(Value::NULL) };
    let (kind, name) = match PropertyId::parse(&name) {
        Some(PropertyId::Custom(n)) if n.len() > 2 => (3.0, n.to_string()),
        Some(PropertyId::Custom(_)) | None => return Ok(Value::NULL),
        Some(p @ PropertyId::Longhand(_)) => (1.0, p.name().to_string()),
        Some(p @ PropertyId::Shorthand(_)) => (2.0, p.name().to_string()),
    };
    let text = rt.string(&name)?;
    array(rt, &[Value::number(kind), text])
}

/// `canonical(propiedad, texto)`: como queda el valor declarado, o `null` si no vale.
fn canonical(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let (Some(name), Some(value)) = (text_of(cx, rt, call.arg(0))?, text_of(cx, rt, call.arg(1))?) else { return Ok(Value::NULL) };
    let mut block = DeclarationBlock::default();
    if value.trim().is_empty() || !block.set_property(&name, &value, false, &ParseOptions::default()) {
        return Ok(Value::NULL);
    }
    let out = block.property_value(&name);
    if out.is_empty() { Ok(Value::NULL) } else { Ok(rt.string(&out)?) }
}

/// Las piezas de `toks[range]`, cada una `[tipo, ...]`: 0 identificador, 1 numero, 2 porcentaje,
/// 3 dimension, 4 funcion (nombre, piezas), 5 parentesis (piezas), 6 coma, 7 delimitador, 8 blanco,
/// 9 lo demas (su texto) y 10 `url` (direccion).
struct Pieces<'a> {
    src: &'a str,
    toks: &'a [Tok<'a>],
    left: usize,
    /// Todo lo creado, sujeto hasta entregar el resultado: la lista a medio hacer solo la conoce
    /// Rust y crear la siguiente pieza puede recolectar.
    kept: Vec<Rooted>,
}

impl Pieces<'_> {
    fn keep(&mut self, rt: &mut Runtime, v: Value) -> Value {
        self.kept.push(rt.root(v));
        v
    }

    fn string(&mut self, rt: &mut Runtime, s: &str) -> Res<Value> {
        let v = rt.string(s)?;
        Ok(self.keep(rt, v))
    }

    fn array(&mut self, rt: &mut Runtime, items: &[Value]) -> Res<Value> {
        let v = array(rt, items)?;
        Ok(self.keep(rt, v))
    }

    fn list(&mut self, rt: &mut Runtime, from: usize, to: usize, depth: usize) -> Res<Option<Value>> {
        let mut items = Vec::new();
        let mut i = from;
        while i < to {
            if self.left == 0 || depth > MAX_DEPTH {
                return Ok(None);
            }
            self.left -= 1;
            let t = &self.toks[i];
            let mut next = i + 1;
            let mut fields = Vec::with_capacity(3);
            // Los numeros son `f32`: su forma corta es la que se escribio (`1.1`, no `1.10000002`).
            let num = |v: f32| Value::number(v.to_string().parse().unwrap_or_default());
            let kind = match &t.token {
                Token::Ident(s) => {
                    fields.push(self.string(rt, s)?);
                    0
                }
                Token::Number { value, .. } => {
                    fields.push(num(*value));
                    1
                }
                Token::Percentage(v) => {
                    fields.push(num(*v));
                    2
                }
                Token::Dimension { value, unit } => {
                    fields.push(num(*value));
                    fields.push(self.string(rt, &unit.to_ascii_lowercase())?);
                    3
                }
                Token::Function(_) | Token::ParenOpen => {
                    let close = (t.close as usize).min(to);
                    next = close + 1;
                    let name = match &t.token {
                        Token::Function(s) => Some(s.to_ascii_lowercase()),
                        _ => None,
                    };
                    if let Some(n) = &name {
                        fields.push(self.string(rt, n)?);
                    }
                    let Some(inner) = self.list(rt, i + 1, close, depth + 1)? else { return Ok(None) };
                    fields.push(inner);
                    if name.is_some() { 4 } else { 5 }
                }
                Token::Comma => 6,
                Token::Delim(c) => {
                    fields.push(self.string(rt, c.encode_utf8(&mut [0; 4]))?);
                    7
                }
                Token::Whitespace => 8,
                Token::Url(u) => {
                    fields.push(self.string(rt, u)?);
                    10
                }
                _ => {
                    fields.push(self.string(rt, &self.src[t.start as usize..t.end as usize])?);
                    9
                }
            };
            fields.insert(0, Value::number(f64::from(kind)));
            items.push(self.array(rt, &fields)?);
            i = next;
        }
        Ok(Some(self.array(rt, &items)?))
    }

    /// El texto de las piezas `from..to`, con los blancos seguidos en uno.
    fn text(&self, from: usize, to: usize) -> String {
        let at = |i: usize| self.toks.get(i).map_or(self.src.len(), |t| t.start as usize);
        let mut out = String::new();
        for i in from..to {
            if self.toks[i].token == Token::Whitespace {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            } else {
                // Con lo que la separa de la siguiente, por si es un comentario.
                out.push_str(self.src.get(at(i)..at(i + 1).max(at(i))).unwrap_or_default());
            }
        }
        out
    }

    /// Un valor sin interpretar: trozos de texto y `[nombre, alternativa | null]` por cada `var()`.
    /// `None` si algun `var()` no vale.
    fn segments(&mut self, rt: &mut Runtime, from: usize, to: usize, depth: usize) -> Res<Option<Value>> {
        let mut items = Vec::new();
        let mut i = from;
        let mut start = from;
        while i < to {
            if self.left == 0 || depth > MAX_DEPTH {
                return Ok(None);
            }
            self.left -= 1;
            let t = &self.toks[i];
            if !matches!(&t.token, Token::Function(f) if f.eq_ignore_ascii_case("var")) {
                i += 1;
                continue;
            }
            let before = self.text(start, i);
            if !before.is_empty() {
                items.push(self.string(rt, &before)?);
            }
            let close = (t.close as usize).min(to);
            let blank = |j: &mut usize| {
                while *j < close && self.toks[*j].token == Token::Whitespace {
                    *j += 1;
                }
            };
            let mut j = i + 1;
            blank(&mut j);
            let name = match self.toks.get(j).filter(|_| j < close).map(|t| &t.token) {
                Some(Token::Ident(n)) if n.len() > 2 && n.starts_with("--") => n.to_string(),
                _ => return Ok(None),
            };
            j += 1;
            blank(&mut j);
            let fallback = if j >= close {
                Value::NULL
            } else if self.toks[j].token == Token::Comma {
                let Some(f) = self.segments(rt, j + 1, close, depth + 1)? else { return Ok(None) };
                f
            } else {
                return Ok(None);
            };
            let name = self.string(rt, &name)?;
            items.push(self.array(rt, &[name, fallback])?);
            i = close + 1;
            start = i;
        }
        let rest = self.text(start, to);
        if !rest.is_empty() {
            items.push(self.string(rt, &rest)?);
        }
        Ok(Some(self.array(rt, &items)?))
    }
}

fn with_pieces(cx: &Cx, rt: &mut Runtime, v: Value, f: impl FnOnce(&mut Pieces<'_>, &mut Runtime, usize) -> Res<Option<Value>>) -> HostResult {
    let Some(text) = text_of(cx, rt, v)? else { return Ok(Value::NULL) };
    let src = token::preprocess(&text);
    let toks = token::tokenize(&src);
    let mut p = Pieces { src: &src, toks: &toks, left: MAX_NODES, kept: Vec::new() };
    Ok(f(&mut p, rt, toks.len())?.unwrap_or(Value::NULL))
}

/// `tree(texto)`: ver [`Pieces::list`], o `null` si es demasiado grande.
fn tree(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    with_pieces(cx, rt, call.arg(0), |p, rt, len| p.list(rt, 0, len, 0))
}

/// `unparsed(texto)`: ver [`Pieces::segments`], o `null`.
fn unparsed(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    with_pieces(cx, rt, call.arg(0), |p, rt, len| p.segments(rt, 0, len, 0))
}

fn element_of(cx: &Cx, rt: &Runtime, v: Value) -> Option<sillar_dom::NodeId> {
    cx.node_of(rt, v).filter(|&n| cx.doc().element(n).is_some())
}

/// `computed(elemento, propiedad)`: el valor computado, sin resolver contra la caja; `null` si el
/// elemento no tiene estilo.
fn computed(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let Some(node) = element_of(cx, rt, call.arg(0)) else { return Ok(Value::NULL) };
    let Some(name) = text_of(cx, rt, call.arg(1))? else { return Ok(Value::NULL) };
    // Como `getComputedStyle`: tambien lo que no se pinta (`display: none`, `<head>`).
    let Some(style) = cx.with_host(|h, d| h.resolved_style(d, node, None)) else { return Ok(Value::NULL) };
    // `line-height` numerico se hereda como numero; resuelto seria una longitud.
    let text = match PropertyId::parse(&name) {
        Some(PropertyId::Longhand(l @ LonghandId::line_height)) => style.get(l).to_css(),
        _ => style.resolved_value(&name),
    };
    Ok(rt.string(&text)?)
}

/// Un numero como lo escribe CSS en Typed OM: seis cifras significativas y, fuera de `[1e-4, 1e6)`,
/// con exponente de dos cifras al menos (`%.6g`).
fn number_text(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "infinity" } else { "-infinity" }.into();
    }
    if v == 0.0 {
        return "0".into();
    }
    let sci = format!("{v:.5e}");
    let Some((mantissa, exp)) = sci.split_once('e') else { return sci };
    let exp: i32 = exp.parse().unwrap_or_default();
    let trim = |s: &str| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s.to_string() };
    if (-4..6).contains(&exp) {
        trim(&format!("{v:.*}", usize::try_from(5 - exp).unwrap_or_default()))
    } else {
        format!("{}e{}{:02}", trim(mantissa), if exp < 0 { '-' } else { '+' }, exp.abs())
    }
}

#[cfg(test)]
mod tests {
    use super::number_text;

    #[test]
    fn los_numeros_se_escriben_como_en_chrome() {
        for (v, s) in [
            (0.1 + 0.2, "0.3"),
            (1e21, "1e+21"),
            (1e-7, "1e-07"),
            (123_456_789.123, "1.23457e+08"),
            (-0.0, "0"),
            (1.0 / 3.0, "0.333333"),
            (1e8, "1e+08"),
            (999_999.0, "999999"),
            (0.000_1, "0.0001"),
            (-12.5, "-12.5"),
            (0.026_458_333_333, "0.0264583"),
        ] {
            assert_eq!(number_text(v), s);
        }
    }
}
