//! Las animaciones y transiciones de lo que esta en un arbol de sombra empiezan y duran como las
//! de fuera, tambien cuando se recalculan todos los estilos.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// Un componente montado durante la carga, con una animacion sin fin.
const PAGE: &str = "<!DOCTYPE html><body><div id=h></div><script>\
var s = h.attachShadow({ mode: 'open' });\
s.innerHTML = '<style>@keyframes spin { to { opacity: 0 } } .h { animation: spin 100s infinite } p { transition: width 100s; width: 10px }</style><div class=h>x</div><p></p>';\
var c = s.querySelector('.h'), p = s.querySelector('p'), log = [];\
c.addEventListener('animationstart', () => log.push('start'));\
c.addEventListener('animationcancel', () => log.push('cancel'));\
</script>";

#[test]
fn a_full_restyle_keeps_the_animations_of_shadow_trees() {
    let mut t = Test::scripted();
    t.load(PAGE);
    for _ in 0..3 {
        t.settle().tick(100);
    }
    // La animacion esta desde la carga; la transicion, desde que cambia la anchura.
    assert_eq!(
        t.js("var a = c.getAnimations()[0]; p.offsetWidth; p.style.width = '90px'; p.offsetWidth; var b = p.getAnimations()[0]; [!!a, !!b, log].join()"),
        "true,true,start"
    );
    // Una capa nueva obliga a recalcular todo el documento.
    t.js("var st = document.createElement('style'); st.textContent = '@layer x { b { color: red } }'; document.head.appendChild(st); 0");
    for _ in 0..3 {
        t.settle().tick(100);
    }
    assert_eq!(t.js("[c.getAnimations()[0] === a, p.getAnimations()[0] === b, log].join()"), "true,true,start");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}
