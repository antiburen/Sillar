use sillar_a11y::limits::clip;
use sillar_dom::{Document, Element, Namespace, NodeId};
use std::collections::HashMap;
use std::rc::Rc;

/// Los espacios de HTML (`ASCII whitespace`); el de no separacion y el braille en blanco no lo son.
pub(crate) fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

pub(crate) fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(is_space).filter(|w| !w.is_empty())
}

pub(crate) fn blank(s: &str) -> bool {
    s.chars().all(is_space)
}

/// El atributo, si dice algo.
pub(crate) fn said<'a>(e: &'a Element, name: &str) -> Option<&'a str> {
    e.attr(name).filter(|v| !blank(v))
}

pub(crate) fn is_true(e: &Element, name: &str) -> bool {
    e.attr(name).is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

/// El nombre del elemento si es de HTML; vacio si no.
pub(crate) fn html(e: &Element) -> Rc<str> {
    if e.namespace == Namespace::Html { e.name.as_str() } else { "".into() }
}

pub(crate) fn svg(e: &Element) -> Rc<str> {
    if e.namespace == Namespace::Svg { e.name.as_str() } else { "".into() }
}

/// El `type` de un `<input>`, en minusculas; `text` si no dice ninguno.
pub(crate) fn input_type(e: &Element) -> String {
    // Ningun tipo conocido pasa de 32 bytes: no se copia un atributo enorme cada vez.
    let t = e.attr("type").map(|t| clip(t.trim_matches(is_space), 32).to_ascii_lowercase()).unwrap_or_default();
    if t.is_empty() { "text".into() } else { t }
}

pub(crate) fn child_element(doc: &Document, n: NodeId, pred: impl Fn(&Element) -> bool) -> Option<NodeId> {
    doc.children(n).find(|&c| doc.element(c).is_some_and(&pred))
}

/// Lo que desactivan los `<fieldset disabled>`: como `forms::disabled`, sin volver a subir por los
/// antepasados ni buscar la leyenda por cada control.
#[derive(Default)]
pub(crate) struct Fieldsets {
    under: HashMap<NodeId, bool>,
    legends: HashMap<NodeId, Option<NodeId>>,
}

impl Fieldsets {
    /// Si `n` esta bajo un `<fieldset disabled>`, fuera de su primera leyenda.
    pub fn disable(&mut self, doc: &Document, n: NodeId) -> bool {
        let mut chain = Vec::new();
        let mut at = n;
        let mut found = false;
        loop {
            if let Some(&known) = self.under.get(&at) {
                found = known;
                break;
            }
            let Some(up) = doc.get(at).and_then(|x| x.parent()) else { break };
            let Some(e) = doc.element(up) else { break };
            chain.push(at);
            if e.is_html("fieldset") && e.attr("disabled").is_some() {
                let legend = *self.legends.entry(up).or_insert_with(|| child_element(doc, up, |c| c.is_html("legend")));
                if legend != Some(at) {
                    found = true;
                    break;
                }
            }
            at = up;
        }
        // Desde arriba: lo que vale para uno vale para lo que tiene debajo sin otro corte.
        for x in chain {
            self.under.insert(x, found);
        }
        found
    }
}
