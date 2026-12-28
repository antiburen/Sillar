//! En una caja absoluta, `height: stretch` (y en `min-height` o `max-height`) llena lo que queda
//! entre sus desplazamientos, menos sus margenes (CSS Sizing 4, 6.1).
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn stretch_en_una_absoluta_descuenta_los_desplazamientos() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body { margin: 0 } #cb { position: relative; height: 100px; width: 100px }
         #cb > * { position: absolute; margin: 2px 0 3px; width: 10px }</style>
         <div id=cb><div id=a style='top: 10px; height: stretch'></div><div id=b style='bottom: 30px; height: -webkit-fill-available'></div>
         <div id=c style='top: 40px; height: 500px; max-height: stretch'></div><div id=d style='top: 40px; height: 0; min-height: stretch'></div>
         <canvas id=e width=10 height=10 style='top: 50px; height: stretch'></canvas></div>",
    );
    // `b` esta en su posicion estatica por arriba (0).
    for (id, h) in [("a", 85), ("b", 65), ("c", 55), ("d", 55), ("e", 45)] {
        assert_eq!(t.js(&format!("{id}.offsetHeight")), h.to_string(), "{id}");
    }
}
