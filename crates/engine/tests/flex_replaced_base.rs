//! La base flexible de un elemento reemplazado no mira sus propios `min-width` y `max-width`
//! (css-flexbox-1, 9.2.3).
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn el_max_width_de_una_imagen_no_achica_su_base() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body { margin: 0 } .f { display: flex; width: 300px; align-items: flex-start }
         canvas { max-width: 100px; min-width: 0; width: auto; height: auto } div div { width: 300px; height: 10px }</style>
         <div class=f><canvas id=a width=300 height=10></canvas><div id=b style='min-width: 0'><div></div></div></div>",
    );
    assert_eq!(t.js("[a.getBoundingClientRect().width, b.offsetWidth].join()"), "100,200");
}
