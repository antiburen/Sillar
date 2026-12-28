//! Quitar un elemento cancela sus animaciones y transiciones, y el aviso le llega a el (CSS
//! Animations 1, 4.2; CSS Transitions 2, 4).
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn lo_quitado_recibe_sus_avisos_de_cancelacion() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>@keyframes k { to { opacity: 0 } } #a { animation: k 100s } p { transition: width 100s; width: 5px }</style>
         <div id=a></div><p id=p></p><script>const log = [];
         for (const e of [a, p]) for (const n of ['animationcancel', 'transitioncancel']) e.addEventListener(n, x => log.push(x.type))</script>",
    );
    t.tick(20);
    t.js("getComputedStyle(p).width; p.style.width = '50px'; getComputedStyle(p).width");
    t.tick(20);
    assert_eq!(t.js("a.remove(); p.remove(); log.join()"), "", "no dentro de remove()");
    t.tick(20);
    t.tick(20);
    assert_eq!(t.js("log.sort().join()"), "animationcancel,transitioncancel");
}
