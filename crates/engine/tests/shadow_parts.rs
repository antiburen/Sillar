//! `::part()` a traves de varios arboles de sombra (css-shadow-parts-1): un anfitrion reexporta
//! con `exportparts` las partes de su sombra, con su nombre o con otro.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// `#outer` (en el documento) > `#middle` (en su sombra) > `#inner` (en la de este): las partes
/// de la sombra de `#middle` son `#mid` y `#middle`, y la de `#middle` por dentro, `#deep`.
const PAGE: &str = "
var css = (text, parent) => { var s = document.createElement('style'); s.textContent = text; parent.appendChild(s); return s; };
var host = (p, id) => { var h = p.appendChild(document.createElement('div')); h.id = id; h.attachShadow({ mode: 'open' }); return h; };
var add = (p, id, part) => { var e = p.appendChild(document.createElement('div')); e.id = id; e.setAttribute('part', part); return e; };
var outer = host(document.body, 'outer'), mid = outer.shadowRoot, box = host(mid, 'middle'), deep = box.shadowRoot;
var near = add(mid, 'near', 'label'), leaf = add(deep, 'leaf', 'label'), other = add(deep, 'other', 'extra');
box.setAttribute('part', 'box');
box.setAttribute('exportparts', 'label: inner-label');
var ml = e => getComputedStyle(e).marginLeft, mt = e => getComputedStyle(e).marginTop;
";

fn page(setup: &str) -> Test {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><head></head><body>");
    t.js(&format!("{PAGE} {setup}; 0"));
    t
}

fn check(t: &mut Test, cases: &[(&str, &str)]) {
    for (script, want) in cases {
        assert_eq!(t.js(script), *want, "{script}");
    }
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn a_part_is_seen_as_far_out_as_it_is_exported() {
    let mut t = page(
        "css('#outer::part(label) { margin-left: 10px } #outer::part(inner-label) { margin-top: 11px } #outer::part(extra) { margin-left: 12px }', document.head);\
         css('#middle::part(label) { margin-right: 13px } #middle::part(inner-label) { margin-bottom: 14px }', mid)",
    );
    check(
        &mut t,
        &[
            ("ml(near)", "10px"),
            // `#middle` la saca como `inner-label`: desde el documento ya no es `label`.
            ("ml(leaf) + mt(leaf)", "0px11px"),
            // Desde la sombra de en medio se ve con el nombre de dentro y no con el de fuera.
            ("getComputedStyle(leaf).marginRight", "13px"),
            ("getComputedStyle(leaf).marginBottom", "0px"),
            // Lo que no se reexporta no sale.
            ("ml(other)", "0px"),
            ("box.setAttribute('exportparts', 'label, extra'); ml(leaf) + mt(leaf) + ml(other)", "10px0px12px"),
            ("box.removeAttribute('exportparts'); ml(leaf) + mt(leaf) + ml(other)", "0px0px0px"),
        ],
    );
}

#[test]
fn exported_parts_follow_every_change() {
    let mut t = page("");
    t.js("var apex = host(document.body, 'top'), in1 = apex.shadowRoot; in1.appendChild(outer);\
          css('#top::part(far) { margin-left: 20px } #top.on::part(far) { margin-top: 21px }', document.head); 0");
    check(
        &mut t,
        &[
            ("ml(leaf)", "0px"),
            // Dos niveles: `#middle` la saca como `inner-label` y `#outer`, como `far`.
            ("outer.setAttribute('exportparts', 'inner-label: far'); ml(leaf)", "20px"),
            ("mt(leaf)", "0px"),
            ("apex.className = 'on'; mt(leaf)", "21px"),
            ("box.removeAttribute('exportparts'); ml(leaf) + mt(leaf)", "0px0px"),
            ("box.setAttribute('exportparts', ' label : inner-label , bad name, :, a:b:c'); ml(leaf)", "20px"),
            ("leaf.setAttribute('part', 'none'); ml(leaf)", "0px"),
            ("leaf.setAttribute('part', 'none label'); ml(leaf)", "20px"),
            ("outer.setAttribute('exportparts', 'label'); ml(leaf)", "0px"),
        ],
    );
}

#[test]
fn a_name_in_a_forwarded_rule_is_looked_up_from_the_tree_of_the_rule() {
    let mut t = page(
        "var kf = px => '@keyframes move { from, to { margin-left: ' + px + 'px } }';\
         css(kf(30), document.head); css(kf(31), mid); css(kf(32), deep);\
         css('#outer::part(far) { animation: move 100s paused }', document.head);\
         box.setAttribute('exportparts', 'label: far'); outer.setAttribute('exportparts', 'far')",
    );
    t.js("var apex = host(document.body, 'top'); apex.shadowRoot.appendChild(outer); css('#outer::part(far) { animation: move 100s paused }', apex.shadowRoot); css(kf(33), apex.shadowRoot); 0");
    // La regla es de la sombra de `#top`: su `@keyframes`, no el de las de mas adentro.
    check(&mut t, &[("ml(leaf)", "33px")]);
}
