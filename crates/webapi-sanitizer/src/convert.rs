//! Del guion a la configuracion y de vuelta, como un diccionario de WebIDL.

use crate::config::{Config, HTML_NS, Lists, MAX_ENTRIES, Name};
use sillar_js::{Rooted, Runtime, Value};
use sillar_webapi_core::bind::{dict_get, list_from, to_str};
use sillar_webapi_core::cx::{Cx, Res};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

const ELEMENT: &str = "SanitizerElementNamespace";
const ATTRIBUTE: &str = "SanitizerAttributeNamespace";

/// Un nombre: una cadena, o un diccionario `dictionary` con `name` y quiza `namespace`.
fn name(cx: &Cx, rt: &mut Runtime, v: Value, default_ns: Option<&str>, dictionary: &str, prefix: &str) -> Res<Name> {
    if !v.is_object() && !v.is_nullish() {
        let local = to_str(cx, rt, v)?;
        return Ok(Name::new(default_ns, &local));
    }
    let local = dict_get(cx, rt, v, "name")?;
    if local.is_undefined() {
        let message = format!("{prefix}Failed to read the 'name' property from '{dictionary}': Required member is undefined.");
        return Err(cx.type_error(rt, &message));
    }
    let local = to_str(cx, rt, local)?.to_string();
    let ns = dict_get(cx, rt, v, "namespace")?;
    Ok(if ns.is_undefined() {
        Name::new(default_ns, &local)
    } else if ns.is_null() {
        Name::new(None, &local)
    } else {
        let ns = to_str(cx, rt, ns)?;
        Name::new((!ns.is_empty()).then_some(ns.as_str()), &local)
    })
}

pub(crate) fn element_name(cx: &Cx, rt: &mut Runtime, v: Value, prefix: &str) -> Res<Name> {
    name(cx, rt, v, Some(HTML_NS), ELEMENT, prefix)
}

pub(crate) fn attribute_name(cx: &Cx, rt: &mut Runtime, v: Value, prefix: &str) -> Res<Name> {
    name(cx, rt, v, None, ATTRIBUTE, prefix)
}

/// Los valores de una secuencia, sujetos mientras se leen.
fn sequence(cx: &Cx, rt: &mut Runtime, v: Value, member: &str, prefix: &str) -> Res<Vec<Rooted>> {
    if !v.is_object() {
        let message = format!("{prefix}Failed to read the '{member}' property from 'SanitizerConfig': The provided value cannot be converted to a sequence.");
        return Err(cx.type_error(rt, &message));
    }
    Ok(list_from(cx, rt, v, MAX_ENTRIES)?.into_iter().map(|v| rt.root(v)).collect())
}

/// Lo que se va leyendo de un diccionario; `repeated` si algun nombre salio dos veces.
struct Reader<'a> {
    cx: &'a Cx,
    prefix: &'a str,
    repeated: bool,
}

impl Reader<'_> {
    /// El miembro `member` de `dictionary` como conjunto de nombres leidos con `read`.
    fn names<T: Ord>(
        &mut self,
        rt: &mut Runtime,
        dictionary: Value,
        member: &str,
        read: impl Fn(&Cx, &mut Runtime, Value, &str) -> Res<T>,
    ) -> Res<Option<BTreeSet<T>>> {
        let v = dict_get(self.cx, rt, dictionary, member)?;
        if v.is_undefined() {
            return Ok(None);
        }
        let prefix = format!("{}Failed to read the '{member}' property from 'SanitizerConfig': ", self.prefix);
        let mut out = BTreeSet::new();
        for item in sequence(self.cx, rt, v, member, self.prefix)? {
            let item = item.get(rt);
            self.repeated |= !out.insert(read(self.cx, rt, item, &prefix)?);
        }
        Ok(Some(out))
    }

    fn elements(&mut self, rt: &mut Runtime, dictionary: Value) -> Res<Option<BTreeMap<Name, Lists>>> {
        let v = dict_get(self.cx, rt, dictionary, "elements")?;
        if v.is_undefined() {
            return Ok(None);
        }
        let prefix = format!("{}Failed to read the 'elements' property from 'SanitizerConfig': ", self.prefix);
        let mut out = BTreeMap::new();
        for item in sequence(self.cx, rt, v, "elements", self.prefix)? {
            let item = item.get(rt);
            let (name, lists, repeated) = element(self.cx, rt, item, &prefix)?;
            self.repeated |= repeated | out.insert(name, lists).is_some();
        }
        Ok(Some(out))
    }

    fn flag(&self, rt: &mut Runtime, dictionary: Value, member: &str) -> Res<Option<bool>> {
        let v = dict_get(self.cx, rt, dictionary, member)?;
        Ok((!v.is_undefined()).then(|| rt.to_boolean(v)))
    }
}

/// Un elemento con sus listas de atributos; `true` si alguna repite un nombre.
pub(crate) fn element(cx: &Cx, rt: &mut Runtime, v: Value, prefix: &str) -> Res<(Name, Lists, bool)> {
    let name = element_name(cx, rt, v, prefix)?;
    let mut r = Reader { cx, prefix, repeated: false };
    let attributes = r.names(rt, v, "attributes", attribute_name)?;
    let remove_attributes = r.names(rt, v, "removeAttributes", attribute_name)?;
    Ok((name, Lists { attributes, remove_attributes }, r.repeated))
}

/// El `target` de una instruccion de proceso: una cadena o `{target}`.
pub(crate) fn target(cx: &Cx, rt: &mut Runtime, v: Value, prefix: &str) -> Res<Box<str>> {
    let v = if v.is_object() || v.is_nullish() {
        let target = dict_get(cx, rt, v, "target")?;
        if target.is_undefined() {
            let message = format!("{prefix}Failed to read the 'target' property from 'SanitizerProcessingInstruction': Required member is undefined.");
            return Err(cx.type_error(rt, &message));
        }
        target
    } else {
        v
    };
    Ok(to_str(cx, rt, v)?.as_str().into())
}

/// Un `SanitizerConfig` (o `null`) en su forma canonica. `invalid` es el comienzo del error de una
/// configuracion que se contradice y `reading` el de un miembro que no se puede leer.
pub(crate) fn dictionary(cx: &Cx, rt: &mut Runtime, v: Value, invalid: &str, reading: &str, permissive: bool) -> Res<Config> {
    let mut r = Reader { cx, prefix: reading, repeated: false };
    // En orden alfabetico, como WebIDL.
    let attributes = r.names(rt, v, "attributes", attribute_name)?;
    let comments = r.flag(rt, v, "comments")?;
    let data = r.flag(rt, v, "dataAttributes")?;
    let elements = r.elements(rt, v)?;
    let urls = r.flag(rt, v, "javascriptURLs")?;
    let instructions = r.names(rt, v, "processingInstructions", target)?;
    let remove_attributes = r.names(rt, v, "removeAttributes", attribute_name)?;
    let remove_elements = r.names(rt, v, "removeElements", element_name)?;
    let remove_instructions = r.names(rt, v, "removeProcessingInstructions", target)?;
    let replace = r.names(rt, v, "replaceWithChildrenElements", element_name)?;
    let repeated = r.repeated;
    let mut config = Config { elements, remove_elements, replace, attributes, remove_attributes, instructions, remove_instructions, ..Config::default() };
    config.complete(comments, data, urls, permissive);
    if repeated || !config.valid(data) {
        return Err(cx.type_error(rt, &format!("{invalid}Invalid Sanitizer configuration.")));
    }
    Ok(config)
}

fn quote(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c < ' ' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn list<T>(out: &mut String, items: impl IntoIterator<Item = T>, mut one: impl FnMut(&mut String, T)) {
    out.push('[');
    for (i, item) in items.into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        one(out, item);
    }
    out.push(']');
}

fn name_members(out: &mut String, n: &Name) {
    out.push_str("\"name\":");
    quote(out, &n.local);
    out.push_str(",\"namespace\":");
    match &n.ns {
        Some(ns) => quote(out, ns),
        None => out.push_str("null"),
    }
}

fn name_object(out: &mut String, n: &Name) {
    out.push('{');
    name_members(out, n);
    out.push('}');
}

/// Lo que da `get()`, en JSON: los miembros y las listas, ordenados.
pub(crate) fn to_json(c: &Config) -> String {
    let mut out = String::from("{");
    let member = |out: &mut String, name: &str| {
        if out.len() > 1 {
            out.push(',');
        }
        quote(out, name);
        out.push(':');
    };
    let names = |out: &mut String, name: &str, set: &Option<BTreeSet<Name>>| {
        if let Some(set) = set {
            member(out, name);
            list(out, set, name_object);
        }
    };
    let targets = |out: &mut String, name: &str, set: &Option<BTreeSet<Box<str>>>| {
        if let Some(set) = set {
            member(out, name);
            list(out, set, |out, t| {
                out.push_str("{\"target\":");
                quote(out, t);
                out.push('}');
            });
        }
    };
    let flag = |out: &mut String, name: &str, v: bool| {
        member(out, name);
        out.push_str(if v { "true" } else { "false" });
    };
    names(&mut out, "attributes", &c.attributes);
    flag(&mut out, "comments", c.comments);
    if c.attributes.is_some() {
        flag(&mut out, "dataAttributes", c.data_attributes);
    }
    if let Some(elements) = &c.elements {
        member(&mut out, "elements");
        list(&mut out, elements, |out, (name, lists)| {
            out.push('{');
            name_members(out, name);
            names(out, "attributes", &lists.attributes);
            names(out, "removeAttributes", &lists.remove_attributes);
            out.push('}');
        });
    }
    flag(&mut out, "javascriptURLs", c.javascript_urls);
    targets(&mut out, "processingInstructions", &c.instructions);
    names(&mut out, "removeAttributes", &c.remove_attributes);
    names(&mut out, "removeElements", &c.remove_elements);
    targets(&mut out, "removeProcessingInstructions", &c.remove_instructions);
    names(&mut out, "replaceWithChildrenElements", &c.replace);
    out.push('}');
    out
}
