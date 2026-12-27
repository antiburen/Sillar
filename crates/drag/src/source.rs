//! Lo que una pulsacion arrastraria.

use sillar_dom::{Document, NodeId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Un elemento con `draggable="true"`: lleva lo que ponga su pagina.
    Element,
    Link,
    Image,
    /// El texto seleccionado.
    Selection,
}

/// Lo que arrastraria pulsar en `hit`; `in_selection`, se pulso sobre lo seleccionado. En un
/// campo o en algo editable el raton selecciona. `css` es lo que dice `-webkit-user-drag` de un
/// elemento: `false` (`none`), `true` (`element`) o nada (`auto`, y manda `draggable`).
pub fn find(doc: &Document, hit: NodeId, in_selection: bool, css: &dyn Fn(NodeId) -> Option<bool>) -> Option<(NodeId, Kind)> {
    if in_selection {
        return Some((hit, Kind::Selection));
    }
    for n in std::iter::once(hit).chain(doc.ancestors(hit)) {
        let Some(e) = doc.element(n) else { continue };
        let typed = || e.attr("type").map(str::to_ascii_lowercase);
        let written = e.is_html("textarea")
            || e.is_html("select")
            || (e.is_html("input") && !matches!(typed().as_deref(), Some("button" | "submit" | "reset" | "image" | "checkbox" | "radio")))
            || e.attr("contenteditable").is_some_and(|v| !v.eq_ignore_ascii_case("false"));
        let kind = if e.is_html("img") && e.attr("src").is_some() {
            Kind::Image
        } else if (e.is_html("a") || e.is_html("area")) && e.attr("href").is_some() {
            Kind::Link
        } else {
            Kind::Element
        };
        // Donde se escribe no se arrastra, ni pidiendolo con `draggable`.
        if written {
            return None;
        }
        let asked = css(n).or_else(|| match e.attr("draggable").map(str::to_ascii_lowercase).as_deref() {
            Some("false") => Some(false),
            Some("true") => Some(true),
            _ => None,
        });
        match asked {
            Some(false) => {}
            Some(true) => return Some((n, kind)),
            _ if kind != Kind::Element => return Some((n, kind)),
            _ => {}
        }
    }
    None
}
