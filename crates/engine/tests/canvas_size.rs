//! Los atributos `width` y `height` de `<canvas>` son su tamano natural: con uno de los dos lados
//! dado por CSS, el otro sigue la proporcion.
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn un_lienzo_con_ancho_de_css_conserva_su_proporcion() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body { margin: 0 } canvas { display: block }</style>
         <canvas id=a width=100 height=50 style='width: 300px'></canvas><canvas id=b width=100 height=50 style='height: 100px'></canvas>
         <canvas id=c width=100 height=50></canvas><div style='width: max-content'><canvas id=d width=10 height=20 style='width: max-content'></canvas></div>",
    );
    let size = |t: &mut Test, id: &str| t.js(&format!("{id}.offsetWidth + 'x' + {id}.offsetHeight"));
    assert_eq!(size(&mut t, "a"), "300x150");
    assert_eq!(size(&mut t, "b"), "200x100");
    assert_eq!(size(&mut t, "c"), "100x50");
    assert_eq!(size(&mut t, "d"), "10x20");
    assert_eq!(t.js("getComputedStyle(c).aspectRatio"), "auto 100 / 50");
}
