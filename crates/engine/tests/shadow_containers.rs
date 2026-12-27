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

/// El elemento que genera un pseudoelemento es el primer contenedor de sus consultas
/// (css-conditional-5): con su nombre, su tamaño y sus unidades `cq*`, tambien en una sombra.
#[test]
fn the_originating_element_is_a_container_of_its_pseudo_elements() {
    check(
        "<!DOCTYPE html><style>.p { container: own / inline-size; width: 300px } .p::before { content: 'x'; margin-left: 1px }\
         @container (min-width: 200px) { .p::before { margin-left: 50px } .p { margin-top: 5px } }\
         @container own (min-width: 200px) { .n::before { margin-right: 51px } }\
         .u::before { content: 'x'; margin-top: 10cqw }</style>\
         <body><div class='p n u' id=p></div>",
        "var mb = (e, side) => getComputedStyle(e, '::before')[side || 'marginLeft'];\
         var h = host(document.body, '<style>:host { container-type: inline-size; width: 400px } @container (width: 400px) { :host::before { content: \"x\"; margin-left: 52px } }</style>');\
         var s = host(document.body, '<style>slot { display: block; width: 200px; container-type: inline-size } @container (width: 400px) { ::slotted(div)::before { content: \"x\"; margin-left: 53px } }</style><slot></slot>');\
         var light = s.appendChild(document.createElement('div')); light.style.cssText = 'width: 400px; container-type: inline-size'",
        &[
            ("mb(p)", "50px"),
            ("mb(p, 'marginRight')", "51px"),
            // Para el propio elemento sigue sin contar.
            ("getComputedStyle(p).marginTop", "0px"),
            ("mb(h)", "52px"),
            ("mb(light)", "53px"),
            ("mb(p, 'marginTop')", "30px"),
            ("p.style.width = '100px'; mb(p)", "1px"),
            ("mb(p, 'marginTop')", "10px"),
            ("p.style.width = '250px'; mb(p)", "50px"),
        ],
    );
}
