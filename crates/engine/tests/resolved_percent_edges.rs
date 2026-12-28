//! `getComputedStyle` da en pixeles los margenes y rellenos porcentuales de una caja (CSSOM,
//! «resolved value»). En un elemento de rejilla el porcentaje es del ancho de su zona.
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn margenes_y_rellenos_porcentuales_en_pixeles() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body { margin: 0 } .g { display: grid; grid-template-columns: 100px; width: 500px; justify-items: start }
         #w { width: 200px }</style>
         <div class=g><div id=a style='margin-left: 50%'>X</div><div id=b style='padding-top: 50%'></div></div>
         <div id=w><div id=c style='padding: 10% 5%; margin-left: 10%'></div><span id=s style='padding-left: 10%'>x</span></div>",
    );
    let of = |t: &mut Test, id: &str, p: &str| t.js(&format!("getComputedStyle({id}).{p}"));
    assert_eq!(of(&mut t, "a", "marginLeft"), "50px");
    assert_eq!(of(&mut t, "b", "paddingTop"), "50px");
    assert_eq!(of(&mut t, "c", "paddingTop"), "20px");
    assert_eq!(of(&mut t, "c", "paddingRight"), "10px");
    assert_eq!(of(&mut t, "c", "paddingInlineStart"), "10px");
    assert_eq!(of(&mut t, "c", "marginLeft"), "20px");
    assert_eq!(of(&mut t, "s", "paddingLeft"), "20px");
}
