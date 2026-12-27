//! Serializacion HTML y XML, `DOMParser` y `XMLSerializer`.

use sillar_dom::{Document, Element, Namespace, NodeData, NodeId};
use sillar_html::{XmlExtra, XmlParser, parse_xml_into};
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::csp::{Trusted, trusted_text};
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::domcore;
use sillar_webapi_core::element::HTML_NS;
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::obj::{DocInfo, ObjData};
use std::rc::Rc;

fn is_html_doc(cx: &Cx, n: NodeId) -> bool {
    sillar_webapi_core::document::is_html_document(cx, &cx.doc(), n)
}

/// `innerHTML` (getter).
pub fn serialize_children(cx: &Cx, n: NodeId) -> String {
    if is_html_doc(cx, n) {
        return sillar_html::serialize(&cx.doc(), n);
    }
    let d = cx.doc();
    let holder = d.element(n).and_then(|e| e.template_contents).unwrap_or(n);
    let mut out = String::new();
    for c in d.children(holder) {
        xml_serialize(cx, &d, c, &mut out);
    }
    out
}
/// `outerHTML` (getter).
pub fn serialize_outer(cx: &Cx, n: NodeId) -> String {
    if is_html_doc(cx, n) {
        return sillar_html::serialize_outer(&cx.doc(), n);
    }
    let d = cx.doc();
    let mut out = String::new();
    xml_serialize(cx, &d, n, &mut out);
    out
}

fn esc(s: &str, attr: bool, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            '\t' if attr => out.push_str("&#x9;"),
            '\n' if attr => out.push_str("&#xA;"),
            '\r' if attr => out.push_str("&#xD;"),
            c => out.push(c),
        }
    }
}

const VOID: &[&str] =
    &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr", "basefont", "bgsound", "frame", "keygen", "param"];

/// Prefijos declarados en el elemento que se escribe y en sus antepasados, el ultimo manda.
type Prefixes = Vec<(String, String)>;

/// El espacio de nombres que `prefix` nombra ahora.
fn bound<'a>(scope: &'a Prefixes, prefix: &str) -> Option<&'a str> {
    scope.iter().rev().find(|x| x.0 == prefix).map(|x| x.1.as_str())
}

/// Los atributos de `e`, con las declaraciones `xmlns:` que les falten a los que tienen espacio
/// de nombres (DOM Parsing and Serialization), como Chrome.
fn xml_attributes(e: &Element, ns: Option<&str>, scope: &mut Prefixes, generated: &mut u32, out: &mut String) {
    for a in &e.attributes {
        let name = a.name.as_str();
        let space = a.namespace.map(|x| x.as_str());
        let space = space.as_deref();
        let declaration = space == Some(sillar_dom::XMLNS_NAMESPACE) || a.namespace.is_none() && a.prefix.is_none() && &*name == "xmlns";
        // Un `xmlns` que contradice al espacio del elemento no se escribe: ya va el suyo.
        if declaration && a.prefix.is_none() && &*name == "xmlns" && ns != Some(&*a.value).filter(|v| !v.is_empty()) {
            continue;
        }
        let prefix = match space {
            _ if declaration => (&*name != "xmlns").then(|| "xmlns".to_string()),
            None => a.prefix.map(|p| p.as_str().to_string()),
            Some(sillar_dom::XML_NAMESPACE) => Some("xml".to_string()),
            Some(space) => {
                let own = a.prefix.map(|p| p.as_str().to_string());
                let known = own
                    .clone()
                    .filter(|p| bound(scope, p) == Some(space))
                    .or_else(|| scope.iter().rev().find(|x| x.1 == space && !x.0.is_empty() && bound(scope, &x.0) == Some(space)).map(|x| x.0.clone()));
                Some(known.unwrap_or_else(|| {
                    let p = own.filter(|p| bound(scope, p).is_none()).unwrap_or_else(|| {
                        *generated += 1;
                        format!("ns{generated}")
                    });
                    out.push_str(&format!(" xmlns:{p}=\""));
                    esc(space, true, out);
                    out.push('"');
                    scope.push((p.clone(), space.to_string()));
                    p
                }))
            }
        };
        out.push(' ');
        if let Some(p) = prefix {
            out.push_str(&p);
            out.push(':');
        }
        out.push_str(&name);
        out.push_str("=\"");
        esc(&a.value, true, out);
        out.push('"');
    }
}

/// Serializacion XML iterativa con declaraciones de espacio de nombres por defecto.
fn xml_serialize(cx: &Cx, d: &Document, top: NodeId, out: &mut String) {
    enum Step {
        Open(NodeId, Option<String>),
        Close(String, usize),
    }
    let mut stack = vec![Step::Open(top, None)];
    let (mut scope, mut generated) = (Prefixes::new(), 0);
    while let Some(step) = stack.pop() {
        match step {
            Step::Close(s, mark) => {
                out.push_str(&s);
                scope.truncate(mark);
            }
            Step::Open(n, inherited) => match d.get(n).map(|x| &x.data) {
                Some(NodeData::Element(e)) => {
                    let ns = sillar_webapi_core::element::namespace_uri(cx, d, n);
                    let prefix = sillar_webapi_core::element::prefix_of(cx, d, n);
                    let q = match &prefix {
                        Some(p) => format!("{p}:{}", e.name),
                        None => e.name.as_str().to_string(),
                    };
                    out.push('<');
                    out.push_str(&q);
                    let mark = scope.len();
                    // Las declaraciones que el elemento ya trae.
                    for a in &e.attributes {
                        if a.namespace.is_some_and(|x| *x.as_str() == *sillar_dom::XMLNS_NAMESPACE) && a.prefix.is_some() {
                            scope.push((a.name.as_str().to_string(), a.value.to_string()));
                        }
                    }
                    let declared = e.attributes.iter().any(|a| a.prefix.is_none() && a.name == *"xmlns" && ns.as_deref() == Some(&*a.value));
                    if prefix.is_none() && ns != inherited && !declared {
                        out.push_str(" xmlns=\"");
                        esc(ns.as_deref().unwrap_or(""), true, out);
                        out.push('"');
                    }
                    if let Some(p) = &prefix {
                        let space = ns.as_deref().unwrap_or("");
                        let own = e.attributes.iter().any(|a| a.prefix.is_some_and(|x| x == *"xmlns") && a.name == **p);
                        if !own && bound(&scope, p) != Some(space) {
                            out.push_str(&format!(" xmlns:{p}=\""));
                            esc(space, true, out);
                            out.push('"');
                            scope.push((p.to_string(), space.to_string()));
                        }
                    }
                    xml_attributes(e, ns.as_deref(), &mut scope, &mut generated, out);
                    let holder = e.template_contents.unwrap_or(n);
                    let kids: Vec<NodeId> = d.children(holder).collect();
                    let html = ns.as_deref() == Some(HTML_NS);
                    if kids.is_empty() {
                        if html && VOID.contains(&&*e.name.as_str()) {
                            out.push_str(" />");
                        } else if html {
                            out.push_str(&format!("></{q}>"));
                        } else {
                            out.push_str("/>");
                        }
                        scope.truncate(mark);
                        continue;
                    }
                    out.push('>');
                    stack.push(Step::Close(format!("</{q}>"), mark));
                    for k in kids.into_iter().rev() {
                        stack.push(Step::Open(k, if prefix.is_none() { ns.clone() } else { inherited.clone() }));
                    }
                }
                Some(NodeData::Text(t)) => esc(t, false, out),
                Some(NodeData::Comment(c)) => {
                    out.push_str("<!--");
                    out.push_str(c);
                    out.push_str("-->");
                }
                Some(NodeData::ProcessingInstruction { target, data }) => {
                    out.push_str("<?");
                    out.push_str(target);
                    out.push(' ');
                    out.push_str(data);
                    out.push_str("?>");
                }
                Some(NodeData::Doctype { name, public_id, system_id }) => {
                    out.push_str("<!DOCTYPE ");
                    out.push_str(name);
                    if !public_id.is_empty() {
                        out.push_str(&format!(" PUBLIC \"{public_id}\""));
                    }
                    if !system_id.is_empty() {
                        if public_id.is_empty() {
                            out.push_str(" SYSTEM");
                        }
                        out.push_str(&format!(" \"{system_id}\""));
                    }
                    out.push('>');
                }
                Some(NodeData::Document | NodeData::DocumentFragment) => {
                    let kids: Vec<NodeId> = d.children(n).collect();
                    for k in kids.into_iter().rev() {
                        stack.push(Step::Open(k, inherited.clone()));
                    }
                }
                None => {}
            },
        }
    }
}

// ---- analizador XML (`sillar_html::XmlParser`) ----

/// Lo que de los elementos analizados no cabe en el arbol.
fn apply_extras(cx: &Cx, extras: Vec<XmlExtra>) {
    let mut s = cx.s.borrow_mut();
    for e in extras {
        let x = s.node_extra.entry(e.node).or_default();
        x.other_ns = e.namespace;
        x.prefix = e.prefix;
    }
}

/// Fragmento XML para `innerHTML` en documentos XML.
pub fn parse_xml_fragment(cx: &Cx, rt: &mut Runtime, context: NodeId, markup: &str) -> Res<NodeId> {
    let ns = sillar_webapi_core::element::namespace_uri(cx, &cx.doc(), context);
    let scope: Vec<(&str, &str)> = ns.iter().map(|ns| ("", ns.as_str())).collect();
    let frag = cx.doc_mut().create(NodeData::DocumentFragment);
    let r = parse_xml_into(&mut cx.doc_mut(), XmlParser::fragment(markup, frag, &scope));
    match r {
        Ok(extras) => {
            apply_extras(cx, extras);
            Ok(frag)
        }
        Err(_) => {
            cx.doc_mut().free_subtree(frag);
            Err(dom_err(cx, rt, "SyntaxError", "The provided markup is invalid XML."))
        }
    }
}

/// Copia un documento analizado aparte dentro del arbol de la ventana.
fn import_document(cx: &Cx, src: &Document, info: DocInfo) -> NodeId {
    let doc = cx.doc_mut().create(NodeData::Document);
    domcore::copy_children(cx, src, doc);
    let mut s = cx.s.borrow_mut();
    s.docs.insert(doc, info);
    s.pending_free.push(doc);
    doc
}

/// Un documento HTML nuevo a partir de `text`; con `shadows`, admite raices de sombra declarativas.
pub(crate) fn parse_html(cx: &Cx, text: &str, url: String, shadows: bool) -> NodeId {
    let options = sillar_html::ParserOptions { scripting: false, declarative_shadow: shadows, ..Default::default() };
    let src = sillar_html::parse_document(text, options);
    let quirks = src.quirks_mode == sillar_dom::QuirksMode::Quirks;
    let doc = import_document(cx, &src, DocInfo { html: true, content_type: "text/html".into(), url: url.into(), quirks });
    // Los scripts de estos documentos nunca se ejecutan.
    sillar_webapi_core::element::mark_scripts_started(cx, doc);
    doc
}

/// El documento de `XMLHttpRequest.responseXML`: sin ventana y con la URL de la respuesta; `None`
/// si no se puede analizar.
fn response_document(cx: &Cx, rt: &mut Runtime, text: &str, html: bool, ty: &str, url: String) -> Res<Option<NodeId>> {
    if text.len() > sillar_webapi_core::limits::MAX_MARKUP_BYTES {
        return Ok(None);
    }
    domcore::check_capacity(cx, rt, text.len() / 2 + 8)?;
    if html {
        return Ok(Some(parse_html(cx, text, url, false)));
    }
    let doc = sillar_webapi_core::document::new_document(cx, rt, DocInfo { html: false, content_type: ty.into(), url: url.into(), quirks: false })?;
    let parsed = parse_xml_into(&mut cx.doc_mut(), XmlParser::document(text, doc));
    Ok(parsed.ok().map(|extras| {
        apply_extras(cx, extras);
        doc
    }))
}

pub fn parse_from_string(cx: &Cx, rt: &mut Runtime, text: &str, ty: &str) -> Res<NodeId> {
    if text.len() > sillar_webapi_core::limits::MAX_MARKUP_BYTES {
        return Err(dom_err(cx, rt, "QuotaExceededError", "Markup too large."));
    }
    domcore::check_capacity(cx, rt, text.len() / 2 + 8)?;
    let url = cx.page.borrow().url.as_str().to_string();
    match ty {
        "text/html" => Ok(parse_html(cx, text, url, false)),
        "text/xml" | "application/xml" | "application/xhtml+xml" | "image/svg+xml" => {
            let doc = sillar_webapi_core::document::new_document(cx, rt, DocInfo { html: false, content_type: ty.into(), url: url.into(), quirks: false })?;
            let r = parse_xml_into(&mut cx.doc_mut(), XmlParser::document(text, doc));
            match r {
                Ok(extras) => apply_extras(cx, extras),
                Err(_) => {
                    // Documento con <parsererror>.
                    let kids: Vec<NodeId> = cx.doc().children(doc).collect();
                    for k in kids {
                        cx.doc_mut().free_subtree(k);
                    }
                    let el = cx.doc_mut().create(NodeData::Element(Element::new(Namespace::Html, "parsererror")));
                    let t = cx.doc_mut().create_text("This page contains the following errors: invalid XML");
                    let _ = cx.doc_mut().append(el, t);
                    let _ = cx.doc_mut().append(doc, el);
                    cx.s.borrow_mut().node_extra.entry(el).or_default().other_ns = Some("http://www.mozilla.org/newlayout/xml/parsererror.xml".into());
                }
            }
            Ok(doc)
        }
        _ => Err(cx.type_error(
            rt,
            &format!("Failed to execute 'parseFromString' on 'DOMParser': The provided value '{ty}' is not a valid enum value of type DOMParserSupportedType."),
        )),
    }
}

pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    // Para `sillar-webapi-net`, que no conoce el analizador: `(texto, es_html, tipo, url)`.
    let c = cx.clone();
    let parse = rt.new_function("", 4, move |rt, call| {
        let text = to_str(&c, rt, call.arg(0))?;
        let html = call.arg(1) == Value::TRUE;
        let ty = to_str(&c, rt, call.arg(2))?;
        let url = to_str(&c, rt, call.arg(3))?;
        match response_document(&c, rt, &text, html, &ty, url.to_string())? {
            Some(doc) => c.wrap(rt, doc),
            None => Ok(Value::NULL),
        }
    });
    cx.set_misc(rt, "responseDocument", parse);
    Cls::new(cx, "DOMParser")
        .ctor(|cx, rt, call| {
            let c = cx.c().get("DOMParser");
            cx.new_obj_for(rt, call, c, ObjData::Plain)
        })
        .method("parseFromString", 2, |cx, rt, call| {
            need(cx, rt, call, 2, "parseFromString")?;
            let text = trusted_text(cx, rt, call.arg(0), Trusted::Html, "DOMParser parseFromString")?;
            let ty = arg_str(cx, rt, call, 1)?;
            let doc = parse_from_string(cx, rt, &text, &ty)?;
            cx.wrap(rt, doc)
        })
        .obj(rt, reg);
    Cls::new(cx, "XMLSerializer")
        .ctor(|cx, rt, call| {
            let c = cx.c().get("XMLSerializer");
            cx.new_obj_for(rt, call, c, ObjData::Plain)
        })
        .method("serializeToString", 1, |cx, rt, call| crate::foreign::node_home(cx, rt, call.arg(0)).enter(rt, |cx, rt| serialize(cx, rt, call)))
        .obj(rt, reg);
    let _ = Value::UNDEFINED;
    Ok(())
}

fn serialize(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    if let Some(a) = sillar_webapi_core::attrs::attr_of(cx, rt, call.arg(0)) {
        let v = sillar_webapi_core::attrs::attr_value(cx, a);
        let mut out = String::new();
        esc(&v, false, &mut out);
        return sv(rt, &out);
    }
    let n = sillar_webapi_core::node::arg_node(cx, rt, call, 0, "serializeToString")?;
    let d = cx.doc();
    let mut out = String::new();
    // En documentos HTML los elementos HTML heredan el espacio XHTML.
    xml_serialize(cx, &d, n, &mut out);
    drop(d);
    sv(rt, &out)
}
