//! `Sanitizer`, `setHTML`, `Document.parseHTML` y la opcion `sanitizer` de `setHTMLUnsafe` y
//! `parseHTMLUnsafe` (HTML).
//!
//! El marcado se analiza aparte, se limpia como arbol ([`apply`]) y solo entonces se inserta: nada
//! de lo que trae se ejecuta ni se carga antes, y no hay un segundo analisis que lo lea de otro modo.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod apply;
mod config;
mod convert;
mod defaults;

use config::Config;
use sillar_dom::{Namespace, NodeId};
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::{Cls, Reg, call, dict_get, need, to_str};
use sillar_webapi_core::csp::{Trusted, trusted_text};
use sillar_webapi_core::cx::{Cx, Res, UNDEF};
use sillar_webapi_core::domcore;
use sillar_webapi_core::element::{mark_scripts_started, this_element};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::node::this_node;
use sillar_webapi_core::obj::{DocInfo, ObjData};
use std::cell::RefCell;
use std::rc::Rc;

/// Lo que guarda un objeto `Sanitizer`.
type Shared = Rc<RefCell<Config>>;

fn this_sanitizer(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<Shared> {
    sanitizer_of(cx, rt, v).ok_or_else(|| cx.type_error(rt, "Illegal invocation"))
}

fn sanitizer_of(cx: &Cx, rt: &Runtime, v: Value) -> Option<Shared> {
    let d = cx.obj_data(rt, v)?;
    cx.s.borrow().objs.get(d).and_then(|o| o.area::<Shared>()).cloned()
}

/// El unico valor de `SanitizerPresets`.
fn preset(cx: &Cx, rt: &mut Runtime, v: Value, prefix: &str) -> Res<Config> {
    let name = to_str(cx, rt, v)?;
    if name.as_str() != "default" {
        let message = format!("{prefix}The provided value '{}' is not a valid enum value of type SanitizerPresets.", name.as_str());
        return Err(cx.type_error(rt, &message));
    }
    Ok(Config::safe_default())
}

fn construct(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    const PREFIX: &str = "Failed to construct 'Sanitizer': ";
    let v = call.arg(0);
    let config = if v.is_undefined() {
        Config::safe_default()
    } else if v.is_object() || v.is_null() {
        convert::dictionary(cx, rt, v, PREFIX, PREFIX, true)?
    } else {
        preset(cx, rt, v, PREFIX)?
    };
    cx.new_obj_for(rt, call, cx.c().get("Sanitizer"), ObjData::area_new(Shared::new(RefCell::new(config))))
}

/// Un metodo que cambia la configuracion con lo que `read` saca de su argumento.
fn change<T: 'static>(class: Cls, method: &'static str, read: fn(&Cx, &mut Runtime, Value, &str) -> Res<T>, apply: fn(&mut Config, T) -> bool) -> Cls {
    class.method(method, 1, move |cx, rt, call| {
        let sanitizer = this_sanitizer(cx, rt, call.this)?;
        need(cx, rt, call, 1, method)?;
        let prefix = format!("Failed to execute '{method}' on 'Sanitizer': ");
        let value = read(cx, rt, call.arg(0), &prefix)?;
        let changed = apply(&mut sanitizer.borrow_mut(), value);
        Ok(Value::boolean(changed))
    })
}

fn boolean_of(_: &Cx, rt: &mut Runtime, v: Value, _: &str) -> Res<bool> {
    Ok(rt.to_boolean(v))
}

pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    let class = Cls::new(cx, "Sanitizer")
        .ctor(construct)
        .method("get", 0, |cx, rt, info| {
            let json = convert::to_json(&this_sanitizer(cx, rt, info.this)?.borrow());
            let json = rt.string(&json)?;
            let parse = cx.misc(rt, "jsonParse");
            call(cx, rt, parse, Value::UNDEFINED, &[json])
        })
        .method("removeUnsafe", 0, |cx, rt, call| {
            let sanitizer = this_sanitizer(cx, rt, call.this)?;
            let changed = sanitizer.borrow_mut().remove_unsafe();
            Ok(Value::boolean(changed))
        });
    let class = change(class, "allowElement", |cx, rt, v, p| convert::element(cx, rt, v, p).map(|e| (e.0, e.1)), |c, e| c.allow_element(e.0, e.1));
    let class = change(class, "removeElement", convert::element_name, Config::remove_element);
    let class = change(class, "replaceElementWithChildren", convert::element_name, Config::replace_element);
    let class = change(class, "allowAttribute", convert::attribute_name, Config::allow_attribute);
    let class = change(class, "removeAttribute", convert::attribute_name, Config::remove_attribute);
    let class = change(class, "setComments", boolean_of, |c, v| std::mem::replace(&mut c.comments, v) != v);
    let class = change(class, "setDataAttributes", boolean_of, Config::set_data_attributes);
    let class = change(class, "setJavascriptURLs", boolean_of, |c, v| std::mem::replace(&mut c.javascript_urls, v) != v);
    let class = change(class, "allowProcessingInstruction", convert::target, Config::allow_instruction);
    let class = change(class, "removeProcessingInstruction", convert::target, Config::remove_instruction);
    class.obj(rt, reg);
    Ok(())
}

/// Un miembro que mete marcado: `setHTML`, `parseHTMLUnsafe`...
#[derive(Clone, Copy)]
struct Entry {
    method: &'static str,
    interface: &'static str,
    /// El diccionario de sus opciones.
    options: &'static str,
    safe: bool,
}

impl Entry {
    fn prefix(self) -> String {
        format!("Failed to execute '{}' on '{}': ", self.method, self.interface)
    }

    /// El marcado (con Trusted Types si nada lo limpia por fuerza) y la configuracion con la que se
    /// limpia, si hay que limpiarlo.
    fn arguments(self, cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<(String, Option<Config>)> {
        if call.args.is_empty() {
            let message = format!("{}1 argument required, but only 0 present.", self.prefix());
            return Err(cx.type_error(rt, &message));
        }
        let markup = if self.safe {
            to_str(cx, rt, call.arg(0))?.to_string()
        } else {
            trusted_text(cx, rt, call.arg(0), Trusted::Html, &format!("{} {}", self.interface, self.method))?
        };
        Ok((markup, self.sanitizer(cx, rt, call.arg(1))?))
    }

    /// `options.sanitizer`; sin el, la de por omision si es seguro y ninguna si no.
    fn sanitizer(self, cx: &Cx, rt: &mut Runtime, options: Value) -> Res<Option<Config>> {
        let by_default = |safe: bool| safe.then(Config::safe_default);
        if options.is_nullish() {
            return Ok(by_default(self.safe));
        }
        if !options.is_object() {
            let message = format!("{}The provided value is not of type '{}'.", self.prefix(), self.options);
            return Err(cx.type_error(rt, &message));
        }
        let v = dict_get(cx, rt, options, "sanitizer")?;
        if v.is_undefined() {
            return Ok(by_default(self.safe));
        }
        if let Some(sanitizer) = sanitizer_of(cx, rt, v) {
            return Ok(Some(sanitizer.borrow().clone()));
        }
        let prefix = self.prefix();
        let reading = format!("{prefix}Failed to read the 'sanitizer' property from '{}': ", self.options);
        Ok(Some(if v.is_object() || v.is_null() { convert::dictionary(cx, rt, v, &prefix, &reading, !self.safe)? } else { preset(cx, rt, v, &reading)? }))
    }
}

/// Si el analizador puede crear las raices de sombra declarativas: son un `<template>`.
fn shadows(config: Option<&Config>) -> bool {
    config.is_none_or(|c| c.keeps_html("template"))
}

/// Los hijos de `target` pasan a ser el marcado, analizado como hijos de `context` y limpio.
fn set_html(cx: &Cx, rt: &mut Runtime, call: &CallInfo, entry: Entry, context: NodeId, target: NodeId) -> HostResult {
    let (markup, config) = entry.arguments(cx, rt, call)?;
    // En un `<script>` no se mete nada sin limpiar de verdad: su texto es codigo.
    let script = cx.doc().element(context).is_some_and(|e| e.name == *"script" && matches!(e.namespace, Namespace::Html | Namespace::Svg));
    if entry.safe && script {
        return UNDEF;
    }
    if markup.len() > sillar_webapi_core::limits::MAX_MARKUP_BYTES {
        return Err(dom_err(cx, rt, "QuotaExceededError", "Markup too large."));
    }
    // Cota previa: cada nodo nuevo necesita un '<' (o es texto entre etiquetas).
    domcore::check_capacity(cx, rt, markup.bytes().filter(|&b| b == b'<').count() + 2)?;
    let parse = if shadows(config.as_ref()) { sillar_html::parse_fragment_with_shadows } else { sillar_html::parse_fragment };
    let fragment = parse(&mut cx.doc_mut(), context, &markup, true);
    if let Some(config) = &config {
        apply::sanitize(&mut cx.doc_mut(), fragment, config, entry.safe);
    }
    mark_scripts_started(cx, fragment);
    if cx.doc().len() > domcore::MAX_NODES {
        cx.doc_mut().free_subtree(fragment);
        return Err(dom_err(cx, rt, "QuotaExceededError", "Too many nodes."));
    }
    cx.s.borrow_mut().pending_free.push(fragment);
    domcore::replace_all(cx, rt, Some(fragment), target)?;
    sillar_webapi_core::insertion::detached_images(cx, rt, target)?;
    let parsed = cx.doc().children(target).collect();
    sillar_webapi_core::custom::upgrade_parsed(cx, rt, target, parsed);
    UNDEF
}

/// Un documento nuevo, sin ventana, con el marcado limpio.
fn parse_html(cx: &Cx, rt: &mut Runtime, call: &CallInfo, entry: Entry) -> HostResult {
    let (markup, config) = entry.arguments(cx, rt, call)?;
    if markup.len() > sillar_webapi_core::limits::MAX_MARKUP_BYTES {
        return Err(dom_err(cx, rt, "QuotaExceededError", "Markup too large."));
    }
    domcore::check_capacity(cx, rt, markup.len() / 2 + 8)?;
    let options = sillar_html::ParserOptions { scripting: false, declarative_shadow: shadows(config.as_ref()), ..Default::default() };
    // Se limpia antes de copiarlo al arbol de la ventana.
    let mut parsed = sillar_html::parse_document(&markup, options);
    if let Some(config) = &config {
        let root = parsed.root();
        apply::sanitize(&mut parsed, root, config, entry.safe);
    }
    let quirks = parsed.quirks_mode == sillar_dom::QuirksMode::Quirks;
    let info = DocInfo { html: true, content_type: "text/html".into(), url: "about:blank".into(), quirks };
    let doc = sillar_webapi_core::document::new_document(cx, rt, info)?;
    domcore::copy_children(cx, &parsed, doc);
    // Los scripts de estos documentos nunca se ejecutan.
    mark_scripts_started(cx, doc);
    cx.wrap(rt, doc)
}

const fn entry(method: &'static str, interface: &'static str, options: &'static str, safe: bool) -> Entry {
    Entry { method, interface, options, safe }
}

/// `setHTML` y `setHTMLUnsafe` de `Element`.
pub fn element_members(c: Cls) -> Cls {
    let mut c = c;
    for e in [entry("setHTML", "Element", "SetHTMLOptions", true), entry("setHTMLUnsafe", "Element", "SetHTMLUnsafeOptions", false)] {
        c = c.method(e.method, 1, move |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let target = cx.doc().element(n).and_then(|x| x.template_contents).unwrap_or(n);
            set_html(cx, rt, call, e, n, target)
        });
    }
    c
}

/// Lo de `ShadowRoot` y los estaticos de `Document`.
pub fn members(class: &str, c: Cls) -> Cls {
    let mut c = c;
    match class {
        "ShadowRoot" => {
            for e in [entry("setHTML", "ShadowRoot", "SetHTMLOptions", true), entry("setHTMLUnsafe", "ShadowRoot", "SetHTMLUnsafeOptions", false)] {
                c = c.method(e.method, 1, move |cx, rt, call| {
                    let root = this_node(cx, rt, call)?;
                    let host = cx.doc().shadow_host(root);
                    let Some(host) = host else { return Err(cx.type_error(rt, "Illegal invocation")) };
                    set_html(cx, rt, call, e, host, root)
                });
            }
        }
        "Document" => {
            for e in [entry("parseHTML", "Document", "ParseHTMLOptions", true), entry("parseHTMLUnsafe", "Document", "ParseHTMLUnsafeOptions", false)] {
                c = c.static_method(e.method, 1, move |cx, rt, call| parse_html(cx, rt, call, e));
            }
        }
        _ => {}
    }
    c
}
