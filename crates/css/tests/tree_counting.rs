//! `sibling-index()` y `sibling-count()` (css-values-5): donde valen, lo que cuentan, como se
//! leen y que se recalcula cuando cambian los hermanos.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_css::*;
use sillar_dom::{Document, NodeId, ShadowMode, ShadowRoot};

const LIST: &str = "<html><body><ul id=l><li id=a></li>texto<li id=b></li> y <li id=c></li></ul></body></html>";

fn read(doc: &Document, e: &StyleEngine, id: &str, property: &str) -> String {
    value(doc, e, id, property)
}

#[test]
fn counts_element_siblings_from_one() {
    let css = "li { z-index: sibling-index(); order: sibling-count(); width: calc(10px * sibling-index());
        height: calc(100px / sibling-count()) } html { z-index: sibling-index() }";
    let (doc, e) = styled(LIST, css);
    for (id, index, width) in [("a", "1", "10px"), ("b", "2", "20px"), ("c", "3", "30px")] {
        assert_eq!(read(&doc, &e, id, "z-index"), index, "{id}");
        assert_eq!(read(&doc, &e, id, "order"), "3", "{id}");
        assert_eq!(read(&doc, &e, id, "width"), width, "{id}");
    }
    let root = doc.document_element().unwrap();
    assert_eq!(e.style(root).unwrap().property_value("z-index"), "1");
}

#[test]
fn two_siblings_with_the_same_rules_do_not_share_a_style() {
    // Con los mismos bloques y el mismo padre, la cache daria a todos el primero calculado.
    let (doc, e) = styled(LIST, "li { z-index: calc(sibling-index() * 10) }");
    assert_eq!([read(&doc, &e, "a", "z-index"), read(&doc, &e, "b", "z-index"), read(&doc, &e, "c", "z-index")], ["10", "20", "30"]);
}

#[test]
fn works_through_variables_registered_properties_shorthands_and_pseudo_elements() {
    let css = "@property --n { syntax: '<integer>'; inherits: false; initial-value: 0 }
        ul { --i: sibling-index() }
        li { z-index: var(--i); --n: sibling-index(); order: var(--n); margin: calc(1px * sibling-index()) }
        #c::before { content: 'x'; width: calc(1px * sibling-index()) }";
    let (doc, mut e) = styled(LIST, css);
    assert_eq!(read(&doc, &e, "b", "z-index"), "2", "la variable se sustituye como texto");
    assert_eq!(read(&doc, &e, "b", "order"), "2");
    assert_eq!(read(&doc, &e, "b", "--n"), "2", "la registrada se computa");
    assert_eq!(read(&doc, &e, "b", "margin-left"), "2px");
    let c = by_id(&doc, "c");
    let before = e.computed_pseudo_style(&doc, &NoState, c, PseudoElement::Before, &std::rc::Rc::new(DeclarationBlock::default()));
    assert_eq!(before.unwrap().property_value("width"), "3px", "el pseudoelemento cuenta como su elemento");
}

fn child(doc: &mut Document, parent: NodeId, name: &str) -> NodeId {
    let n = doc.create_element(name);
    doc.append(parent, n).unwrap();
    n
}

#[test]
fn inserting_and_removing_siblings_restyles_only_who_counts() {
    let (mut doc, mut e) = styled(LIST, "#c { z-index: sibling-index(); order: sibling-count() } #a::before { content: ''; order: sibling-count() }");
    let list = by_id(&doc, "l");
    let (a, b, c) = (by_id(&doc, "a"), by_id(&doc, "b"), by_id(&doc, "c"));
    let see = |e: &StyleEngine, doc: &Document| {
        let before = e.pseudo_style(a, PseudoElement::Before).unwrap().property_value("order");
        format!("{} {} {before}", read(doc, e, "c", "z-index"), read(doc, e, "c", "order"))
    };
    assert_eq!(see(&e, &doc), "3 3 3");

    let added = child(&mut doc, list, "li");
    e.node_inserted(&doc, added);
    let stats = e.restyle(&doc, &NoState);
    assert_eq!(see(&e, &doc), "3 4 4");
    assert_eq!(stats.elements, 3, "el nuevo, `#c` y `#a`: `#b` no cuenta nada");

    let (prev, next) = (doc.get(b).unwrap().prev_sibling(), doc.get(b).unwrap().next_sibling());
    doc.detach(b);
    e.node_removed(&doc, list, b, prev, next);
    e.restyle(&doc, &NoState);
    assert_eq!(see(&e, &doc), "2 3 3");

    // Texto de por medio: no cambia nada ni recalcula a nadie.
    let text = doc.create_text("mas");
    doc.append(list, text).unwrap();
    e.node_inserted(&doc, text);
    assert_eq!(e.restyle(&doc, &NoState).elements, 0);

    // Movido a otro padre, cuenta alli, y alli se vuelve a apuntar.
    let body = doc.get(list).unwrap().parent().unwrap();
    let (prev, next) = (doc.get(c).unwrap().prev_sibling(), doc.get(c).unwrap().next_sibling());
    doc.detach(c);
    e.node_removed(&doc, list, c, prev, next);
    doc.append(body, c).unwrap();
    e.node_inserted(&doc, c);
    e.restyle(&doc, &NoState);
    assert_eq!([read(&doc, &e, "c", "z-index"), read(&doc, &e, "c", "order")], ["2", "2"]);
    let added = child(&mut doc, body, "p");
    e.node_inserted(&doc, added);
    e.restyle(&doc, &NoState);
    assert_eq!(read(&doc, &e, "c", "order"), "3");
}

#[test]
fn a_tree_outside_cannot_count_inside_a_shadow() {
    let mut doc = dom("<html><body id=body><div id=x></div><div id=host><i id=light></i></div></body></html>");
    let host = by_id(&doc, "host");
    let root = doc.attach_shadow(host, ShadowRoot::new(host, ShadowMode::Open)).unwrap();
    let first = child(&mut doc, root, "p");
    let part = child(&mut doc, root, "p");
    doc.set_attr(part, "part", "x");
    let slot = child(&mut doc, root, "slot");
    let mut e = StyleEngine::new(Device::default());
    // Desde fuera, `::part()` no ve la posicion: 0 (css-values-5, referencias de arbol).
    e.add_sheet(sheet("#host::part(x) { z-index: sibling-index(); order: calc(sibling-count() + 7) }"), Origin::Author);
    e.set_shadow_sheets(
        root,
        vec![sheet(
            "p { left: calc(1px * sibling-index()) }
             :host { z-index: sibling-index(); order: sibling-count() }
             ::slotted(i) { z-index: calc(sibling-index() * 10) }",
        )],
    );
    e.restyle(&doc, &NoState);
    let of = |n: NodeId, p: &str| e.style(n).unwrap().property_value(p);
    assert_eq!([of(part, "z-index"), of(part, "order")], ["0", "7"]);
    assert_eq!([of(first, "left"), of(part, "left")], ["1px", "2px"], "dentro de la sombra se cuentan sus hijos");
    assert_eq!([of(host, "z-index"), of(host, "order")], ["2", "2"], ":host cuenta en el arbol de fuera");
    assert_eq!(of(by_id(&doc, "light"), "z-index"), "10", "lo asignado a un slot, entre sus hermanos del DOM");
    let _ = slot;
}

#[test]
fn a_container_query_counts_from_the_container() {
    let page = "<html><body id=body><div id=skip></div><div id=c><span id=s></span></div></body></html>";
    let css = "#c { container-type: inline-size; width: 200px }
        @container (width = calc(100px * sibling-index())) { span { z-index: 5 } }";
    let (mut doc, mut e) = styled(page, css);
    let c = by_id(&doc, "c");
    e.set_container_size(c, Some((200.0, 0.0)));
    e.restyle(&doc, &NoState);
    assert_eq!(read(&doc, &e, "s", "z-index"), "5");
    let body = by_id(&doc, "body");
    let skip = by_id(&doc, "skip");
    let (prev, next) = (doc.get(skip).unwrap().prev_sibling(), doc.get(skip).unwrap().next_sibling());
    doc.detach(skip);
    e.node_removed(&doc, body, skip, prev, next);
    e.restyle(&doc, &NoState);
    assert_eq!(read(&doc, &e, "s", "z-index"), "auto", "el contenedor es ahora el primero");
}

#[test]
fn where_it_is_valid_and_how_it_reads() {
    let back = |declaration: &str| {
        let block = DeclarationBlock::parse(declaration, &ParseOptions::default());
        let name = declaration.split(':').next().unwrap();
        block.property_value(name)
    };
    for (written, read) in [
        ("z-index: sibling-index()", "sibling-index()"),
        ("z-index: SIBLING-COUNT( )", "sibling-count()"),
        ("z-index: calc(sibling-index())", "sibling-index()"),
        ("z-index: calc(2 * sibling-index())", "calc(2 * sibling-index())"),
        ("left: calc(1px * sibling-index( ))", "calc(1px * sibling-index())"),
        ("left: calc(1% * sibling-index())", "calc(1% * sibling-index())"),
        ("rotate: calc(sibling-index() * 2rad * pi)", "calc(360deg * sibling-index())"),
        ("animation-duration: calc(100ms * sibling-count())", "calc(0.1s * sibling-count())"),
    ] {
        assert_eq!(back(written), read, "{written}");
    }
    for wrong in [
        "z-index: sibling-index(1)",
        "z-index: sibling-count(1px)",
        "left: calc(10 * sibling-index())",
        "left: calc(1px * sibling-index(100px))",
        "opacity: calc(1ms * sibling-index())",
    ] {
        assert_eq!(back(wrong), "", "{wrong}");
    }
    assert!(supports_declaration("z-index", "sibling-index()"));
    assert!(!supports_declaration("z-index", "sibling-index(2)"));
    // Fuera de una declaracion no significa nada: ni en una consulta de medios ni como inicial.
    for query in ["(min-width: calc(1px * sibling-index()))", "(width > calc(0px * sibling-count()))"] {
        let (doc, e) = styled(LIST, &format!("@media {query} {{ li {{ z-index: 1 }} }}"));
        assert_eq!(read(&doc, &e, "a", "z-index"), "auto", "{query}");
    }
    let css = "@property --n { syntax: '<integer>'; inherits: false; initial-value: sibling-index() } li { z-index: var(--n, 9) }";
    let (doc, e) = styled(LIST, css);
    assert_eq!(read(&doc, &e, "a", "z-index"), "9", "la regla no registra nada");
}
