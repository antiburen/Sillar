//! Las cajas de los hijos directos de una raiz de sombra van en la de su anfitrion: quitarlos o
//! cambiar su texto se tiene que ver.
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn changes_to_the_children_of_a_shadow_root_reach_the_layout() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0; font: 20px monospace'><div id=h style='display:inline-block'><span id=a>abc</span></div>");
    t.js("var s = h.attachShadow({ mode: 'open' }); s.innerHTML = '<slot></slot>'; var w = () => h.offsetWidth; 0");
    let one = t.js("w() / 3");
    let steps = [
        // Se quita una ranura que era hija directa de la raiz: lo que recibia deja de pintarse.
        ("s.firstChild.remove(); [w(), a.offsetWidth].join()", "0,0"),
        ("s.innerHTML = '<b>xx</b>'; w() / ONE", "2"),
        ("s.firstChild.remove(); w() / ONE", "0"),
        ("var text = s.appendChild(document.createTextNode('xxxx')); w() / ONE", "4"),
        ("text.data = 'x'; w() / ONE", "1"),
        ("text.remove(); w() / ONE", "0"),
    ];
    for (script, want) in steps {
        assert_eq!(t.js(&script.replace("ONE", &one)), want, "{script}");
    }
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}
