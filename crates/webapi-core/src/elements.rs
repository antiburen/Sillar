//! El reflejo de atributos de contenido y lo que el nucleo necesita saber de cada elemento: foco, edicion, texto y
//! la interfaz de los de SVG. Las clases `HTML*Element`, `SVGElement` y `MathMLElement` estan en `sillar-webapi-dom` (`elements`).

use crate::bind::*;
use crate::csp::{Trusted, trusted_text};
use crate::cx::{Cx, Res, UNDEF};
use crate::domcore::{self, get_attr, has_attr};
use crate::element::this_element;
use crate::exc::dom_err;
use sillar_dom::{Document, Namespace, NodeData, NodeId};
use sillar_js::{CallInfo, HostResult, Runtime, Value};

/// Forma de reflejar un atributo de contenido.
#[derive(Clone, Copy)]
#[doc(hidden)] // interno de sillar-webapi
pub enum R {
    /// Cadena.
    S(&'static str),
    /// Cadena `[LegacyNullToEmptyString]`: `null` se escribe como "".
    N(&'static str),
    /// URL resuelta contra la base.
    U(&'static str),
    /// Booleano (presencia).
    B(&'static str),
    /// Entero con valor por defecto.
    L(&'static str, i32),
    /// Entero no negativo con valor por defecto.
    Ul(&'static str, u32),
    /// Entero positivo (mayor que cero) con valor por defecto.
    Up(&'static str, u32),
    /// Enumerado: valores, valor si falta, valor si no es valido.
    E(&'static str, &'static [&'static str], &'static str, &'static str),
    /// `preload` de un medio: sin atributo o desconocido, `metadata`; vacio, `auto` (como Chrome).
    Preload,
    /// `DOMTokenList`.
    T(&'static str),
    /// `crossOrigin`/`referrerPolicy` nulables enumerados.
    Cors(&'static str),
    /// Cadena que entra por Trusted Types como `TrustedHTML`, con el nombre del sumidero.
    Markup(&'static str, &'static str),
    /// URL que entra por Trusted Types como `TrustedScriptURL`, con el nombre del sumidero.
    ScriptUrl(&'static str, &'static str),
}

/// "rules for parsing integers".
pub fn parse_int(s: &str) -> Option<i64> {
    let s = s.trim_start_matches(['\t', '\n', '\u{c}', '\r', ' ']);
    let (neg, rest) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let digits: &str = &rest[..rest.bytes().take_while(u8::is_ascii_digit).count()];
    if digits.is_empty() {
        return None;
    }
    let mut v: i64 = 0;
    for b in digits.bytes() {
        v = v.saturating_mul(10).saturating_add((b - b'0') as i64);
        if v > 1 << 40 {
            break;
        }
    }
    Some(if neg { -v } else { v })
}
/// "rules for parsing floating-point number values".
pub fn parse_float(s: &str) -> Option<f64> {
    let s = s.trim_start_matches(['\t', '\n', '\u{c}', '\r', ' ']);
    let end = s
        .char_indices()
        .take_while(|&(i, c)| c.is_ascii_digit() || c == '.' || c == 'e' || c == 'E' || ((c == '-' || c == '+') && (i == 0 || s[..i].ends_with(['e', 'E']))))
        .count();
    let mut t = &s[..end];
    while !t.is_empty() {
        if let Ok(v) = t.parse::<f64>() {
            // Lo que redondea a infinito es un error: no se prueba con menos cifras.
            return v.is_finite().then_some(if v == 0.0 { 0.0 } else { v });
        }
        t = &t[..t.len() - 1];
    }
    None
}

/// El lector de un atributo que es una URL: resuelta contra la base.
fn url_getter(a: &'static str) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
    move |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        let Some(v) = get_attr(&cx.doc(), n, a) else { return sv(rt, "") };
        let out = match crate::page::resolve(cx, &v) {
            Some(u) => u.as_str().to_string(),
            None => v,
        };
        sv(rt, &out)
    }
}

/// El escritor de un atributo que es un sumidero de Trusted Types.
fn trusted_setter(a: &'static str, kind: Trusted, sink: &'static str) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
    move |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        let v = trusted_text(cx, rt, call.arg(0), kind, sink)?;
        domcore::set_attribute(cx, rt, n, None, None, a, &v)?;
        UNDEF
    }
}

#[doc(hidden)] // interno de sillar-webapi
pub fn reflect(c: Cls, prop: &'static str, r: R) -> Cls {
    match r {
        R::S(a) => {
            let (g, s) = crate::element::reflect_str(a);
            c.accessor(prop, g, s)
        }
        R::N(a) => {
            let (g, _) = crate::element::reflect_str(a);
            c.accessor(prop, g, move |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let v = if call.arg(0).is_null() { String::new() } else { arg_str(cx, rt, call, 0)?.into() };
                domcore::set_attribute(cx, rt, n, None, None, a, &v)?;
                UNDEF
            })
        }
        R::Markup(a, sink) => {
            let (g, _) = crate::element::reflect_str(a);
            c.accessor(prop, g, trusted_setter(a, Trusted::Html, sink))
        }
        R::ScriptUrl(a, sink) => c.accessor(prop, url_getter(a), trusted_setter(a, Trusted::ScriptUrl, sink)),
        R::U(a) => c.accessor(prop, url_getter(a), move |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let v = arg_str(cx, rt, call, 0)?;
            domcore::set_attribute(cx, rt, n, None, None, a, &v)?;
            UNDEF
        }),
        R::B(a) => c.accessor(
            prop,
            move |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                boolean(has_attr(&cx.doc(), n, a))
            },
            move |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                if to_bool(rt, call.arg(0)) {
                    domcore::set_attribute(cx, rt, n, None, None, a, "")?;
                } else {
                    domcore::remove_attribute(cx, rt, n, None, a)?;
                }
                UNDEF
            },
        ),
        R::L(a, def) => c.accessor(
            prop,
            move |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let v = cx.doc().attr(n, a).and_then(parse_int).filter(|v| *v >= i32::MIN as i64 && *v <= i32::MAX as i64);
                let v = match v {
                    Some(v) if def == -1 && v < 0 => -1,
                    Some(v) => v,
                    None => def as i64,
                };
                num(v as f64)
            },
            move |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let v = to_i32(cx, rt, call.arg(0))?;
                if def == -1 && v < 0 {
                    return Err(dom_err(cx, rt, "IndexSizeError", "The value provided is negative."));
                }
                domcore::set_attribute(cx, rt, n, None, None, a, &v.to_string())?;
                UNDEF
            },
        ),
        R::Ul(a, def) | R::Up(a, def) => {
            let positive = matches!(r, R::Up(..));
            c.accessor(
                prop,
                move |cx, rt, call| {
                    let n = this_element(cx, rt, call)?;
                    let v = cx.doc().attr(n, a).and_then(parse_int).filter(|v| *v >= if positive { 1 } else { 0 } && *v <= i32::MAX as i64);
                    num(v.unwrap_or(def as i64) as f64)
                },
                move |cx, rt, call| {
                    let n = this_element(cx, rt, call)?;
                    let v = to_u32(cx, rt, call.arg(0))?;
                    if positive && v == 0 {
                        return Err(dom_err(cx, rt, "IndexSizeError", "The value provided is 0, which is an invalid size."));
                    }
                    let v = if v > i32::MAX as u32 { def } else { v };
                    domcore::set_attribute(cx, rt, n, None, None, a, &v.to_string())?;
                    UNDEF
                },
            )
        }
        R::Preload => c.accessor(
            prop,
            move |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let out = match cx.doc().attr(n, "preload") {
                    Some("") => "auto",
                    s => ["none", "metadata", "auto"].into_iter().find(|x| s.is_some_and(|s| x.eq_ignore_ascii_case(s))).unwrap_or("metadata"),
                };
                sv(rt, out)
            },
            move |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let v = arg_str(cx, rt, call, 0)?;
                domcore::set_attribute(cx, rt, n, None, None, "preload", &v)?;
                UNDEF
            },
        ),
        R::E(a, values, missing, invalid) => c.accessor(
            prop,
            move |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let out = match cx.doc().attr(n, a) {
                    None => missing,
                    Some(s) => values.iter().find(|x| x.eq_ignore_ascii_case(s)).copied().unwrap_or(invalid),
                };
                sv(rt, out)
            },
            move |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let v = arg_str(cx, rt, call, 0)?;
                domcore::set_attribute(cx, rt, n, None, None, a, &v)?;
                UNDEF
            },
        ),
        R::T(a) => c.accessor(
            prop,
            move |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                crate::attrs::token_list(cx, rt, n, a, prop)
            },
            move |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let v = arg_str(cx, rt, call, 0)?;
                domcore::set_attribute(cx, rt, n, None, None, a, &v)?;
                UNDEF
            },
        ),
        R::Cors(a) => c.accessor(
            prop,
            move |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let cors = cx.doc().attr(n, a).map(|s| s.eq_ignore_ascii_case("use-credentials"));
                match cors {
                    None => Ok(Value::NULL),
                    Some(true) => sv(rt, "use-credentials"),
                    Some(false) => sv(rt, "anonymous"),
                }
            },
            move |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                if call.arg(0).is_nullish() {
                    domcore::remove_attribute(cx, rt, n, None, a)?;
                } else {
                    let v = arg_str(cx, rt, call, 0)?;
                    domcore::set_attribute(cx, rt, n, None, None, a, &v)?;
                }
                UNDEF
            },
        ),
    }
}

// ---- HTMLElement ----

/// Elementos enfocables por defecto (tabIndex 0).
pub fn default_focusable(d: &Document, n: NodeId) -> bool {
    let Some(e) = d.element(n) else { return false };
    if e.namespace != Namespace::Html {
        return e.namespace == Namespace::Svg && *e.name.as_str() == *"a" && e.attributes.iter().any(|a| *a.name.as_str() == *"href");
    }
    match &*e.name.as_str() {
        "a" | "area" => e.attr("href").is_some(),
        "button" | "select" | "textarea" | "iframe" => true,
        "input" => !e.attr("type").is_some_and(|t| t.eq_ignore_ascii_case("hidden")),
        "summary" => d.get(n).and_then(|x| x.parent()).is_some_and(|p| {
            d.element(p).is_some_and(|pe| pe.is_html("details")) && d.children(p).find(|&c| d.element(c).is_some_and(|x| x.is_html("summary"))) == Some(n)
        }),
        _ => e.attr("contenteditable").is_some_and(|v| !v.eq_ignore_ascii_case("false")),
    }
}

const BLOCKISH: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "details",
    "dialog",
    "dd",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "tr",
    "ul",
    "summary",
    "caption",
];

/// `innerText` sin estilos: omite contenido no renderizado y pone saltos de linea en `<br>` y
/// alrededor de bloques, segun las etiquetas. Con estilos manda [`crate::inner_text`].
pub(crate) fn approximate_text(d: &Document, n: NodeId) -> String {
    let mut out = String::new();
    let mut stack: Vec<(NodeId, bool)> = d.children(n).collect::<Vec<_>>().into_iter().rev().map(|c| (c, false)).collect();
    while let Some((c, closing)) = stack.pop() {
        if closing {
            if !out.ends_with('\n') && !out.is_empty() {
                out.push('\n');
            }
            continue;
        }
        match d.get(c).map(|x| &x.data) {
            Some(NodeData::Text(t)) => {
                let pre = d.ancestors(c).any(|a| d.element(a).is_some_and(|e| e.is_html("pre") || e.is_html("textarea")));
                if pre {
                    out.push_str(t);
                } else {
                    let mut last_space = out.ends_with(' ') || out.ends_with('\n') || out.is_empty();
                    for ch in t.chars() {
                        if ch.is_ascii_whitespace() {
                            if !last_space {
                                out.push(' ');
                                last_space = true;
                            }
                        } else {
                            out.push(ch);
                            last_space = false;
                        }
                    }
                }
            }
            Some(NodeData::Element(e)) => {
                let name = e.name.as_str();
                if e.namespace == Namespace::Html && matches!(&*name, "script" | "style" | "template" | "noscript" | "head" | "title")
                    || e.namespace == Namespace::Svg && matches!(&*name, "title" | "desc" | "metadata" | "style" | "script")
                    || e.attr("hidden").is_some()
                {
                    continue;
                }
                if e.is_html("br") {
                    while out.ends_with(' ') {
                        out.pop();
                    }
                    out.push('\n');
                    continue;
                }
                let block = match e.namespace {
                    Namespace::Html => BLOCKISH.contains(&&*name),
                    // Chrome separa el texto de SVG en su propia linea.
                    Namespace::Svg => &*name == "text",
                    Namespace::MathMl | Namespace::Other => false,
                };
                if block {
                    while out.ends_with(' ') {
                        out.pop();
                    }
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    stack.push((c, true));
                } else if (e.is_html("td") || e.is_html("th")) && !out.is_empty() && !out.ends_with('\n') && !out.ends_with('\t') {
                    out.push('\t');
                }
                let kids: Vec<NodeId> = d.children(c).collect();
                for k in kids.into_iter().rev() {
                    stack.push((k, false));
                }
            }
            _ => {}
        }
    }
    let t = out.trim_end_matches([' ', '\n']).trim_start_matches(' ');
    t.to_string()
}

#[doc(hidden)] // interno de sillar-webapi
pub fn set_inner_text(cx: &Cx, rt: &mut Runtime, n: NodeId, v: &str) -> HostResult {
    let frag = rendered_fragment(cx, rt, v)?;
    domcore::replace_all(cx, rt, Some(frag), n)?;
    UNDEF
}

/// El «rendered text fragment» de `innerText` y `outerText` (HTML): cada salto (CR LF, CR o LF) es un
/// `<br>`, y el texto entre ellos, un nodo de texto.
#[doc(hidden)] // interno de sillar-webapi
pub fn rendered_fragment(cx: &Cx, rt: &mut Runtime, v: &str) -> Res<NodeId> {
    domcore::check_capacity(cx, rt, 2 * v.bytes().filter(|&b| b == b'\r' || b == b'\n').count() + 2)?;
    let frag = cx.doc_mut().create(NodeData::DocumentFragment);
    cx.s.borrow_mut().pending_free.push(frag);
    let mut rest = v;
    loop {
        let end = rest.find(['\r', '\n']);
        let line = &rest[..end.unwrap_or(rest.len())];
        if !line.is_empty() {
            let t = cx.doc_mut().create_text(line);
            domcore::append(cx, rt, t, frag)?;
        }
        let Some(i) = end else { return Ok(frag) };
        let br = domcore::create_element(cx, rt, Namespace::Html, "br")?;
        domcore::append(cx, rt, br, frag)?;
        rest = &rest[i + if rest[i..].starts_with("\r\n") { 2 } else { 1 }..];
    }
}

/// El elemento es editable (`contenteditable` heredado o `designMode`).
pub fn is_editable(d: &Document, n: NodeId) -> bool {
    let mut cur = Some(n);
    while let Some(x) = cur {
        if let Some(v) = get_attr(d, x, "contenteditable") {
            let v = v.to_ascii_lowercase();
            if v.is_empty() || v == "true" || v == "plaintext-only" {
                return true;
            }
            if v == "false" && !d.has_edit_context(x) {
                return false;
            }
        }
        if d.has_edit_context(x) {
            return true;
        }
        cur = d.get(x).and_then(|y| y.parent()).filter(|&p| d.element(p).is_some());
    }
    d.design_mode && d.root_of(n) == d.root()
}

/// La raiz de una zona editable por `contenteditable`: su padre no lo es.
pub(crate) fn is_editing_host(d: &Document, n: NodeId) -> bool {
    let parent = d.get(n).and_then(|x| x.parent()).filter(|&p| d.element(p).is_some());
    (get_attr(d, n, "contenteditable").is_some() || d.has_edit_context(n)) && is_editable(d, n) && !parent.is_some_and(|p| is_editable(d, p))
}

/// La raiz editable que contiene a `n`, sin contar `designMode`.
#[doc(hidden)] // interno de sillar-webapi
pub fn editing_host_of(d: &Document, n: NodeId) -> Option<NodeId> {
    let start = if d.element(n).is_some() { n } else { d.get(n)?.parent()? };
    std::iter::once(start).chain(d.ancestors(start)).find(|&e| is_editing_host(d, e))
}

/// Interfaz de un elemento de SVG por su nombre.
pub(crate) fn svg_interface(tag: &str) -> Option<&'static str> {
    Some(match tag {
        "svg" => "SVGSVGElement",
        "path" => "SVGPathElement",
        "rect" => "SVGRectElement",
        "circle" => "SVGCircleElement",
        "ellipse" => "SVGEllipseElement",
        "line" => "SVGLineElement",
        "polyline" => "SVGPolylineElement",
        "polygon" => "SVGPolygonElement",
        "g" => "SVGGElement",
        "defs" => "SVGDefsElement",
        "use" => "SVGUseElement",
        "image" => "SVGImageElement",
        "foreignObject" => "SVGForeignObjectElement",
        "switch" => "SVGSwitchElement",
        "a" => "SVGAElement",
        "symbol" => "SVGSymbolElement",
        "text" => "SVGTextElement",
        "tspan" => "SVGTSpanElement",
        "textPath" => "SVGTextPathElement",
        "clipPath" => "SVGClipPathElement",
        "mask" => "SVGMaskElement",
        "pattern" => "SVGPatternElement",
        "marker" => "SVGMarkerElement",
        "linearGradient" => "SVGLinearGradientElement",
        "radialGradient" => "SVGRadialGradientElement",
        "stop" => "SVGStopElement",
        "title" => "SVGTitleElement",
        "desc" => "SVGDescElement",
        "metadata" => "SVGMetadataElement",
        "style" => "SVGStyleElement",
        "script" => "SVGScriptElement",
        "filter" => "SVGFilterElement",
        "feImage" => "SVGFEImageElement",
        "view" => "SVGViewElement",
        "mpath" => "SVGMPathElement",
        "animate" => "SVGAnimateElement",
        "set" => "SVGSetElement",
        "animateMotion" => "SVGAnimateMotionElement",
        "animateTransform" => "SVGAnimateTransformElement",
        _ => return None,
    })
}
