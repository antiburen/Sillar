//! Interpolar entre `currentcolor` y un color de la sintaxis antigua da un `rgb()` (CSS Color 4,
//! 12.1), y el valor resuelto no deja `currentcolor` a medias.
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn la_mezcla_con_currentcolor_se_resuelve_en_srgb() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>#t { color: rgb(200, 0, 0) }</style><div id=t></div><script>
         function mid(prop, from, to) {
             var a = t.animate({ [prop]: [from, to] }, { duration: 1000 });
             a.pause();
             a.currentTime = 500;
             var v = getComputedStyle(t)[prop];
             a.cancel();
             return v;
         }
         </script>",
    );
    for prop in ["borderTopColor", "outlineColor", "caretColor", "accentColor", "backgroundColor"] {
        assert_eq!(t.js(&format!("mid('{prop}', 'currentcolor', 'rgb(0, 100, 0)')")), "rgb(100, 50, 0)", "{prop}");
    }
    assert_eq!(
        t.js("mid('filter', 'drop-shadow(0px 0px 0px currentcolor)', 'drop-shadow(10px 10px rgb(0, 100, 0))')"),
        "drop-shadow(rgb(100, 50, 0) 5px 5px 0px)"
    );
    // Con un color de otro espacio, en Oklab, como entre dos fijos.
    assert!(t.js("mid('backgroundColor', 'currentcolor', 'oklab(0.5 0 0)')").starts_with("oklab("));
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}
