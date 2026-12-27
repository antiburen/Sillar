//! Estilos encapsulados: hojas de sombra, `:host`, `::slotted()`, `::part()`, herencia por el
//! arbol aplanado y orden de los contextos de encapsulado.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_css::*;
use sillar_dom::{Document, NodeId, ShadowMode, ShadowRoot};

/// `<div id=host class=h><span id=light slot=s>x</span><b id=unassigned>y</b></div>` con una raiz
/// `<p id=inner part=label><slot name=s></slot></p>`.
fn page() -> (Document, NodeId) {
    let mut doc = dom("<html><body id=body><div id=host class=h><span id=light slot=s>x</span><b id=unassigned slot=none>y</b></div></body></html>");
    let host = by_id(&doc, "host");
    let root = doc.attach_shadow(host, ShadowRoot::new(host, ShadowMode::Open)).unwrap();
    let p = doc.create_element("p");
    doc.set_attr(p, "id", "inner");
    doc.set_attr(p, "part", "label");
    let s = doc.create_element("slot");
    doc.set_attr(s, "name", "s");
    doc.append(p, s).unwrap();
    doc.append(root, p).unwrap();
    (doc, root)
}

fn styled_shadow(doc_css: &str, shadow_css: &str) -> (Document, StyleEngine, NodeId) {
    let (doc, root) = page();
    let mut e = StyleEngine::new(Device::default());
    e.add_sheet(sheet(doc_css), Origin::Author);
    e.set_shadow_sheets(root, vec![sheet(shadow_css)]);
    e.restyle(&doc, &NoState);
    (doc, e, root)
}

fn val(_doc: &Document, e: &StyleEngine, n: NodeId, p: &str) -> String {
    e.style(n).unwrap_or_else(|| panic!("sin estilo")).property_value(p)
}

fn inner(doc: &Document, root: NodeId) -> NodeId {
    doc.children(root).next().unwrap()
}

#[test]
fn encapsulado() {
    let (doc, e, root) = styled_shadow("p { top: 1px } span { top: 2px }", "p { top: 3px } span { top: 4px }");
    // Las reglas del documento no entran en la sombra y las de la sombra no salen.
    assert_eq!(val(&doc, &e, inner(&doc, root), "top"), "3px");
    assert_eq!(value(&doc, &e, "light", "top"), "2px");
    // El hijo sin slot no se pinta ni tiene estilo.
    assert!(e.style(by_id(&doc, "unassigned")).is_none());
}

#[test]
fn herencia_por_el_arbol_aplanado() {
    let (doc, e, _) = styled_shadow("#host { color: rgb(1, 2, 3) }", "p { color: rgb(9, 9, 9) }");
    // `light` hereda del slot, que hereda de `p` dentro de la sombra.
    assert_eq!(value(&doc, &e, "light", "color"), "rgb(9, 9, 9)");
}

#[test]
fn host_slotted_y_part() {
    let (doc, e, root) = styled_shadow(
        "#host { left: 1px } #host::part(label) { right: 5px } span { bottom: 1px }",
        ":host { left: 2px; top: 7px } :host(.h) { width: 3px } :host(.zz) { height: 3px } ::slotted(span) { bottom: 9px; right: 4px } p { right: 6px }",
    );
    // Entre normales gana el contexto exterior; lo que no pisa el documento se aplica.
    assert_eq!(value(&doc, &e, "host", "left"), "1px");
    assert_eq!(value(&doc, &e, "host", "top"), "7px");
    assert_eq!(value(&doc, &e, "host", "width"), "3px");
    assert_eq!(value(&doc, &e, "host", "height"), "auto");
    assert_eq!(value(&doc, &e, "light", "bottom"), "1px");
    assert_eq!(value(&doc, &e, "light", "right"), "4px");
    // `::part()` del documento gana a la regla interior.
    assert_eq!(val(&doc, &e, inner(&doc, root), "right"), "5px");
}

/// `:host::part()` (css-shadow-parts-1): las reglas de una sombra llegan a sus propias partes, con
/// la especificidad y el orden de las demas suyas.
#[test]
fn host_part_desde_la_propia_sombra() {
    let (doc, e, root) = styled_shadow(
        "",
        ":host::part(label) { left: 1px; top: 1px } p[part=label] { top: 2px; right: 2px } \
         :host::part(label) { right: 3px } :host(.h)::part(label) { bottom: 4px } \
         :host(.zz)::part(label) { width: 5px } div::part(label) { height: 6px } :host::part(other) { height: 7px }",
    );
    let p = inner(&doc, root);
    assert_eq!(val(&doc, &e, p, "left"), "1px");
    // Misma especificidad que `p[part=label]`: decide el orden.
    assert_eq!(val(&doc, &e, p, "top"), "2px");
    assert_eq!(val(&doc, &e, p, "right"), "3px");
    assert_eq!(val(&doc, &e, p, "bottom"), "4px");
    assert_eq!(val(&doc, &e, p, "width"), "auto");
    assert_eq!(val(&doc, &e, p, "height"), "auto");
    // Ni al anfitrion ni a lo ranurado.
    assert_eq!(value(&doc, &e, "host", "left"), "auto");
    assert_eq!(value(&doc, &e, "light", "left"), "auto");
}

#[test]
fn importantes_invierten_el_orden() {
    let (doc, e, _) = styled_shadow("#host { left: 1px !important }", ":host { left: 2px !important }");
    assert_eq!(value(&doc, &e, "host", "left"), "2px");
}

#[test]
fn selectores_de_sombra() {
    for s in [
        ":host",
        ":host(.a)",
        ":host-context(.dark) p",
        "::slotted(span)",
        "slot::slotted(.x)",
        "x-a::part(label)",
        "x-a::part(a b):hover",
        "::slotted(p)::before",
    ] {
        let list = parse_selector_list(s).unwrap_or_else(|| panic!("no se analiza {s}"));
        assert_eq!(list.to_css(), s);
    }
    for bad in [":not(::slotted(p))", "::slotted(p span)", "::part()", "::slotted(p) span"] {
        assert!(parse_selector_list(bad).is_none(), "{bad} deberia fallar");
    }
}

#[test]
fn las_reglas_de_una_sombra_no_ven_por_encima_del_anfitrion() {
    // Ni los antepasados del anfitrion ni sus hermanos existen para ellas; el anfitrion, solo
    // como `:host`.
    let (mut doc, root) = page();
    let host = by_id(&doc, "host");
    let before = doc.create_element("b");
    doc.insert_before(by_id(&doc, "body"), before, Some(host)).unwrap();
    let mut e = StyleEngine::new(Device::default());
    let css = "body p { top: 1px } html > body > div > p { left: 1px } b + .h p { right: 1px } b ~ div p { bottom: 1px }
        :host p { width: 1px } :host(.h) > p { height: 1px } div p { min-width: 1px } :host-context(body) p { min-height: 1px }";
    e.set_shadow_sheets(root, vec![sheet(css)]);
    e.restyle(&doc, &NoState);
    let p = inner(&doc, root);
    for (property, want) in [
        ("top", "auto"),
        ("left", "auto"),
        ("right", "auto"),
        ("bottom", "auto"),
        ("width", "1px"),
        ("height", "1px"),
        ("min-width", "auto"),
        ("min-height", "1px"),
    ] {
        assert_eq!(val(&doc, &e, p, property), want, "{property}");
    }
}
