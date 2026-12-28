//! El texto de la informacion orientativa de un nodo (HTML, «The title attribute» y «advisory
//! information»): el `title` del elemento o de su antepasado HTML mas cercano en el arbol aplanado
//! (como Chrome, cruza las sombras), y el `<title>` hijo de un elemento SVG.

use crate::{Document, Element, Namespace, NodeId};

/// Caracteres que se dicen como mucho (con el `…` del corte caben en el tope del protocolo).
const MAX_CHARS: usize = 1024;

/// Un solo salto de linea por cada uno y no mas de [`MAX_CHARS`] caracteres.
pub fn normalized<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    let (mut out, mut n, mut cr) = (String::new(), 0, false);
    for c in parts.flat_map(str::chars) {
        let lf_of_crlf = cr && c == '\n';
        cr = c == '\r';
        if lf_of_crlf {
            continue;
        }
        if n == MAX_CHARS {
            out.pop();
            out.push('\u{2026}');
            break;
        }
        out.push(if cr { '\n' } else { c });
        n += 1;
    }
    out
}

/// El `title` que da un elemento SVG: el texto de su primer hijo `<title>` (en un `<a>`, antes su
/// `xlink:title`, como Chrome). El `<svg>` raiz de un documento SVG no da ninguno.
fn svg_title(doc: &Document, n: NodeId, e: &Element) -> Option<String> {
    if e.name == *"a"
        && let Some(x) = e.attributes.iter().find(|a| a.name == *"title" && a.namespace.is_some()).filter(|a| !a.value.is_empty())
    {
        return Some(normalized(std::iter::once(&*x.value)));
    }
    if Some(n) == doc.document_element() {
        return None;
    }
    let title = doc.children(n).find(|c| doc.element(*c).is_some_and(|t| t.namespace == Namespace::Svg && t.name == *"title"))?;
    let text = normalized(doc.descendants(title).filter_map(|c| doc.get(c)?.as_text()));
    Some(text.trim().to_string())
}

/// La informacion orientativa de `n` y el elemento del que sale. `None`: ningun `title` la da ni la
/// niega; con el texto vacio, la niega (`title=""`).
pub fn advisory(doc: &Document, n: NodeId) -> Option<(NodeId, String)> {
    for a in doc.flat_chain(n) {
        let Some(e) = doc.element(a) else { continue };
        match e.namespace {
            // El `title` de `link` y `style` nombra una hoja de estilos, y no se hereda el de fuera.
            Namespace::Html if e.is_html("link") || e.is_html("style") => return Some((a, String::new())),
            Namespace::Html => {
                if let Some(t) = e.attr("title") {
                    return Some((a, normalized(std::iter::once(t))));
                }
            }
            Namespace::Svg => {
                if let Some(t) = svg_title(doc, a, e) {
                    return Some((a, t));
                }
            }
            _ => {}
        }
    }
    None
}
