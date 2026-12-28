//! `transition-property` con el nombre logico de una propiedad alcanza a la fisica que le toca
//! (CSS Logical 1, 4).
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn una_propiedad_logica_nombrada_transiciona() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>div { transition: 100s linear -50s }
         #a { transition-property: margin-inline } #b { transition-property: padding-block-start }
         #c { direction: rtl; transition-property: margin-inline-start }</style>
         <div id=a></div><div id=b></div><div id=c></div>",
    );
    let v = t.js("getComputedStyle(a).marginLeft; getComputedStyle(b).paddingTop; getComputedStyle(c).marginRight;
         a.style.margin = '0 20px'; b.style.padding = '20px'; c.style.margin = '0 20px';
         [getComputedStyle(a).marginLeft, getComputedStyle(a).marginRight, getComputedStyle(b).paddingTop, getComputedStyle(b).paddingBottom,
          getComputedStyle(c).marginRight, getComputedStyle(c).marginLeft].join()");
    assert_eq!(v, "10px,10px,10px,20px,10px,20px");
}
