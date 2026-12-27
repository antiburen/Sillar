//! Limpiar un arbol recien analizado, que nada ha visto todavia: se quitan y sustituyen nodos
//! sin registros de mutacion ni pasos de retirada.

use crate::config::{Config, HTML_NS, MATHML_NS, Name, SVG_NS, XLINK_NS};
use crate::defaults::{UNSAFE_HTML, UNSAFE_SVG};
use sillar_dom::{Attribute, Document, Element, Namespace, NodeData, NodeId};

enum Fate {
    Remove,
    /// Fuera el, y sus hijos en su sitio.
    Unwrap,
    Keep,
}

/// Limpia lo que cuelga de `root` (y de sus plantillas y raices de sombra). Con `safe` quita ademas
/// lo que ejecuta codigo, diga lo que diga `config`.
pub(crate) fn sanitize(d: &mut Document, root: NodeId, config: &Config, safe: bool) {
    let mut parents = vec![root];
    while let Some(parent) = parents.pop() {
        let mut cursor = d.get(parent).and_then(|n| n.first_child());
        let mut dropped = false;
        while let Some(child) = cursor {
            let next = d.get(child).and_then(|n| n.next_sibling());
            let fate = match d.get(child).map(|n| &n.data) {
                Some(NodeData::Element(e)) => fate(e, config, safe),
                Some(NodeData::Comment(_)) if !config.comments => Fate::Remove,
                Some(NodeData::ProcessingInstruction { target, .. }) => {
                    let allowed = config.instructions.as_ref().is_none_or(|s| s.contains(target));
                    let removed = config.remove_instructions.as_ref().is_some_and(|s| s.contains(target));
                    if allowed && !removed { Fate::Keep } else { Fate::Remove }
                }
                _ => Fate::Keep,
            };
            dropped |= !matches!(fate, Fate::Keep);
            cursor = match fate {
                Fate::Remove => {
                    d.free_subtree(child);
                    next
                }
                Fate::Unwrap => {
                    let mut first = None;
                    while let Some(kid) = d.get(child).and_then(|n| n.first_child()) {
                        if d.insert_before(parent, kid, Some(child)).is_err() {
                            break;
                        }
                        first.get_or_insert(kid);
                    }
                    d.free_subtree(child);
                    first.or(next)
                }
                Fate::Keep => {
                    if d.element(child).is_some() {
                        attributes(d, child, config, safe);
                        parents.push(child);
                        parents.extend(d.element(child).and_then(|e| e.template_contents));
                        parents.extend(d.shadow_root(child));
                    }
                    next
                }
            };
        }
        if dropped {
            join_text(d, parent);
        }
    }
}

/// Une los textos que quedan juntos al quitar algo: Chrome limpia mientras analiza y el analisis
/// no deja dos seguidos.
fn join_text(d: &mut Document, parent: NodeId) {
    let mut cursor = d.get(parent).and_then(|n| n.first_child());
    while let Some(first) = cursor {
        cursor = d.get(first).and_then(|n| n.next_sibling());
        if d.get(first).is_none_or(|n| n.as_text().is_none()) {
            continue;
        }
        let mut more = String::new();
        while let Some(next) = cursor
            && let Some(text) = d.get(next).and_then(|n| n.as_text())
        {
            more.push_str(text);
            cursor = d.get(next).and_then(|n| n.next_sibling());
            d.free_subtree(next);
        }
        if !more.is_empty()
            && let Some(NodeData::Text(text)) = d.data_mut(first)
        {
            text.push_str(&more);
        }
    }
}

fn namespace(e: &Element) -> Option<&'static str> {
    match e.namespace {
        Namespace::Html => Some(HTML_NS),
        Namespace::Svg => Some(SVG_NS),
        Namespace::MathMl => Some(MATHML_NS),
        Namespace::Other => None,
    }
}

fn element_name(e: &Element) -> Name {
    Name::new(namespace(e), &e.name.as_str())
}

fn fate(e: &Element, config: &Config, safe: bool) -> Fate {
    let name = element_name(e);
    let unsafe_one = match e.namespace {
        Namespace::Html => UNSAFE_HTML.contains(&&*name.local),
        Namespace::Svg => UNSAFE_SVG.contains(&&*name.local),
        _ => false,
    };
    if safe && unsafe_one || config.remove_elements.as_ref().is_some_and(|s| s.contains(&name)) {
        Fate::Remove
    } else if config.replace.as_ref().is_some_and(|s| s.contains(&name)) {
        Fate::Unwrap
    } else if config.elements.as_ref().is_some_and(|m| !m.contains_key(&name)) {
        Fate::Remove
    } else {
        Fate::Keep
    }
}

fn attributes(d: &mut Document, n: NodeId, config: &Config, safe: bool) {
    let Some(e) = d.element(n) else { return };
    let element = element_name(e);
    let lists = config.elements.as_ref().and_then(|m| m.get(&element));
    let keep: Vec<bool> = e
        .attributes
        .iter()
        .map(|a| {
            let name = Name::new(a.namespace.map(|n| n.as_str()).as_deref(), &a.name.as_str());
            let listed = |s: Option<&std::collections::BTreeSet<Name>>| s.is_some_and(|s| s.contains(&name));
            let own = lists.and_then(|l| l.attributes.as_ref());
            if listed(lists.and_then(|l| l.remove_attributes.as_ref())) {
                return false;
            }
            let allowed = match &config.attributes {
                Some(global) => global.contains(&name) || listed(own) || config.data_attributes && name.is_data(),
                None => own.is_none_or(|s| s.contains(&name)) && !listed(config.remove_attributes.as_ref()),
            };
            let handler = safe && a.namespace.is_none() && a.name.as_str().strip_prefix("on").is_some_and(sillar_webapi_core::events::known_handler);
            allowed && !handler && (config.javascript_urls && !safe || !runs_script(&element, a))
        })
        .collect();
    if keep.contains(&false)
        && let Some(e) = d.element_mut(n)
    {
        let mut kept = keep.iter();
        e.attributes.retain(|_| kept.next() == Some(&true));
    }
}

/// Un atributo que navega a una URL `javascript:`, o que la anima hasta un `href`.
fn runs_script(element: &Name, a: &Attribute) -> bool {
    let ns = element.ns.as_deref();
    let local = &*element.local;
    let plain = a.namespace.is_none();
    let href = a.name == *"href" && a.namespace.is_none_or(|n| n == *XLINK_NS);
    if ns == Some(SVG_NS) && plain && a.name == *"attributeName" && matches!(local, "animate" | "animateTransform" | "set") {
        return matches!(&*a.value, "href" | "xlink:href");
    }
    let navigates = match ns {
        Some(HTML_NS) => {
            let attribute = a.name.as_str();
            plain
                && matches!((local, &*attribute), ("a" | "area" | "base", "href") | ("button" | "input", "formaction") | ("form", "action") | ("iframe", "src"))
        }
        Some(SVG_NS) => local == "a" && href,
        Some(MATHML_NS) => href,
        _ => false,
    };
    navigates && sillar_url::Url::parse(&a.value).is_ok_and(|u| u.scheme() == "javascript")
}
