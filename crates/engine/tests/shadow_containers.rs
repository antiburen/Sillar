//! Las consultas de contenedor buscan el contenedor por el arbol aplanado: atraviesan los arboles
//! de sombra en los dos sentidos.
#![forbid(unsafe_code)]

mod common;
use common::*;

fn check(page: &str, setup: &str, cases: &[(&str, &str)]) {
    let mut t = Test::scripted();
    t.load(page);
    t.js(&format!("var ml = e => getComputedStyle(e).marginLeft; var host = (p, html) => {{ var h = p.appendChild(document.createElement('div')); h.attachShadow({{ mode: 'open' }}).innerHTML = html; return h; }}; {setup}; 0"));
    for (script, want) in cases {
        assert_eq!(t.js(script), *want, "{script}");
    }
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// Como en Chrome, con las mismas reglas.
#[test]
fn a_query_finds_containers_across_shadow_trees() {
    check(
        "<!DOCTYPE html><style>.cq { container: cn / inline-size; width: 300px }\
         @container cd (min-width: 100px) { .q2 { margin-left: 31px } } @container cn (min-width: 100px) { .q4::part(k) { margin-left: 34px } }</style>\
         <body><div class=cq id=cq></div>",
        "var a = host(cq, '<style>@container cn (min-width: 100px) { .q1 { margin-left: 30px } } @container (min-width: 100px) { .q5 { margin-left: 35px } }</style><div class=q1></div><div class=q5></div>');\
         var b = host(document.body, '<style>.in { container: cd / inline-size; width: 300px }</style><div class=in><slot></slot></div>');\
         var c = host(document.body, '<style>.in { container: cs / inline-size; width: 300px } @container cs (min-width: 100px) { ::slotted(.q3) { margin-left: 32px } }</style><div class=in><slot></slot></div>');\
         var q2 = b.appendChild(document.createElement('div')); q2.className = 'q2'; var q3 = c.appendChild(document.createElement('div')); q3.className = 'q3';\
         var d = host(cq, '<div part=k></div>'); d.className = 'q4'",
        &[
            ("ml(a.shadowRoot.querySelector('.q1'))", "30px"),
            ("ml(a.shadowRoot.querySelector('.q5'))", "35px"),
            ("ml(q2)", "31px"),
            ("ml(q3)", "32px"),
            ("ml(d.shadowRoot.firstChild)", "34px"),
        ],
    );
}

/// Sin ninguna `@container` en el documento, las de una sombra tambien siguen al contenedor.
#[test]
fn a_query_that_only_a_shadow_tree_has_follows_its_container() {
    check(
        "<!DOCTYPE html><body>",
        "var h = host(document.body, '<style>.cq { container-type: inline-size; width: 300px } @container (min-width: 200px) { .q { margin-left: 40px } }</style><div class=cq><div class=q></div></div>');\
         var box = h.shadowRoot.querySelector('.cq'), q = h.shadowRoot.querySelector('.q')",
        &[("ml(q)", "40px"), ("box.style.width = '100px'; ml(q)", "0px"), ("box.style.width = '250px'; ml(q)", "40px")],
    );
}
