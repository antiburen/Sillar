//! Que es editable por `contenteditable`, `designMode` o `editContext`.

use sillar_dom::{Document, NodeId};

/// Profundidad que se sube buscando el editable.
const MAX_DEPTH: usize = 4096;

/// `n` es editable por su `contenteditable` heredado o, sin el, por `design`.
fn editable(doc: &Document, n: NodeId, design: bool) -> bool {
    for e in std::iter::once(n).chain(doc.ancestors(n)).take(MAX_DEPTH) {
        if let Some(v) = doc.attr(e, "contenteditable") {
            if v.is_empty() || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("plaintext-only") {
                return true;
            }
            if v.eq_ignore_ascii_case("false") && !doc.has_edit_context(e) {
                return false;
            }
        }
        // Un elemento con `editContext` es editable como uno con `contenteditable`.
        if doc.has_edit_context(e) {
            return true;
        }
    }
    // Como Chrome, `designMode` no entra en las sombras.
    design && !doc.is_shadow_root(doc.root_of(n))
}

/// El editable que contiene a `n`: el ancestro editable mas alto sin salir de lo editable.
pub fn editing_host(doc: &Document, n: NodeId) -> Option<NodeId> {
    let design = doc.design_mode;
    let start = if doc.element(n).is_some() { n } else { doc.get(n)?.parent()? };
    let mut host = None;
    for e in std::iter::once(start).chain(doc.ancestors(start)).take(MAX_DEPTH) {
        if doc.element(e).is_none() || !editable(doc, e, design) {
            break;
        }
        host = Some(e);
        // En `designMode` se edita el cuerpo, no la raiz.
        if design && doc.element(e).is_some_and(|x| x.is_html("body")) {
            break;
        }
    }
    host
}
