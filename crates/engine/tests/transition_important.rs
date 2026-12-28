//! Una transicion en curso gana a las declaraciones importantes y a las animaciones de scripts;
//! las demas animaciones ceden ante lo importante (CSS Cascade 5, 6.4).
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn una_transicion_no_salta_por_ser_importante_el_destino() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>div, div::before { transition: color 100s linear -50s; color: rgb(0, 0, 0) !important }
         div::before { content: 'x' } .x, .x::before { color: rgb(200, 0, 0) !important }</style><div id=a></div>",
    );
    let v = t.js("getComputedStyle(a).color; getComputedStyle(a, '::before').color; a.className = 'x';
         [getComputedStyle(a).color, getComputedStyle(a, '::before').color].join(';')");
    assert_eq!(v, "rgb(100, 0, 0);rgb(100, 0, 0)");
    t.tick(101_000);
    assert_eq!(t.js("getComputedStyle(a).color"), "rgb(200, 0, 0)");
}

#[test]
fn una_animacion_de_script_queda_debajo_de_la_transicion() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>div { transition: opacity 100s linear -50s; opacity: 0 } .x { opacity: 1 }</style><div id=a></div>");
    let v = t.js("getComputedStyle(a).opacity; a.className = 'x'; getComputedStyle(a).opacity;
         a.animate({ opacity: [0.2, 0.2] }, { duration: 1000000 }); getComputedStyle(a).opacity");
    assert_eq!(v, "0.5");
}

#[test]
fn cancelada_la_transicion_lo_importante_vuelve_a_ganar() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>div { transition: opacity 100s linear -50s; opacity: 0 } .x { opacity: 1 }</style><div id=a></div>");
    let v = t.js("getComputedStyle(a).opacity; a.className = 'x'; getComputedStyle(a).opacity;
         a.animate({ opacity: [0.2, 0.2] }, { duration: 1000000 }); getComputedStyle(a).opacity;
         a.style.cssText = 'transition: none; opacity: 0.7 !important'; getComputedStyle(a).opacity");
    assert_eq!(v, "0.7");
}
