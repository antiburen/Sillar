//! Que elemento activa un `click` (DOM, "dispatch": el "activation target").

use crate::forms::{input_type, tag};
use sillar_dom::{Document, Namespace, NodeId};

/// El `href` de un `<a>` de SVG o, si no lo tiene, su `xlink:href`.
pub fn svg_href(d: &Document, n: NodeId) -> Option<&str> {
    let e = d.element(n).filter(|e| e.namespace == Namespace::Svg && e.name == *"a")?;
    let find = |plain: bool| e.attributes.iter().find(|a| a.name == *"href" && a.namespace.is_none() == plain);
    find(true).or_else(|| find(false)).map(|a| &*a.value)
}

fn has_activation(d: &Document, n: NodeId) -> bool {
    if svg_href(d, n).is_some() {
        return !crate::elements::is_editable(d, n);
    }
    match tag(d, n).as_deref().unwrap_or_default() {
        // Un enlace en una zona editable no se sigue: ahi se escribe.
        "a" | "area" => crate::domcore::has_attr(d, n, "href") && !crate::elements::is_editable(d, n),
        "button" | "label" | "summary" => true,
        "input" => !matches!(
            input_type(d, n).as_str(),
            "hidden" | "text" | "search" | "tel" | "url" | "email" | "password" | "number" | "range" | "date" | "month" | "week" | "time" | "datetime-local"
        ),
        _ => false,
    }
}

/// El objetivo o, solo si el evento burbujea, el primero de su camino (con ranuras y sombras) que
/// tenga comportamiento de activacion.
pub fn activation_target(d: &Document, target: NodeId, bubbles: bool, composed: bool) -> Option<NodeId> {
    let root = d.root_of(target);
    std::iter::successors(Some(target), |&n| crate::shadow::parent_of(d, n, composed, root).filter(|_| bubbles)).find(|&n| has_activation(d, n))
}
