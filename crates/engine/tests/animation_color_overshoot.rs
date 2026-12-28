//! Una curva que se pasa del final en un fundido desde `transparent`: el color sigue mas alla y
//! el alfa se queda en 1 antes de deshacer la premultiplicacion (CSS Color 4, 12.3).
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn el_rebote_de_un_fundido_no_oscurece() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><div id=a></div>");
    let v = t.js("const x = a.animate({ backgroundColor: ['transparent', 'rgb(0, 128, 0)'] }, { duration: 100, easing: 'linear(0, 1.5 50%, 1)' });
         x.pause(); x.currentTime = 50; getComputedStyle(a).backgroundColor");
    assert_eq!(v, "rgb(0, 192, 0)");
}
