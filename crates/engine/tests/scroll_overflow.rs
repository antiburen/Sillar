//! La zona desplazable de `scrollWidth`/`scrollHeight` (CSS Overflow 3, 2.2): el relleno rodea
//! las cajas de margen de lo que va en flujo, con los margenes negativos restando.
#![forbid(unsafe_code)]

mod common;
use common::*;

fn sizes(t: &mut Test, id: &str) -> String {
    t.js(&format!("{id}.scrollWidth + 'x' + {id}.scrollHeight"))
}

#[test]
fn un_margen_negativo_al_final_no_deja_relleno_de_mas() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body { margin: 0 } .w { width: 80px; height: 80px; padding: 1px 4px 8px 16px; overflow: hidden }
         .w > div { margin: -100px; width: 300px; height: 300px }
         #col { width: 20px; padding: 10px 20px; overflow: auto } #col > div { margin: -5px -7px; height: 30px }</style>
         <div id=b class=w><div></div></div><div id=g class=w style='display: grid'><div></div></div>
         <div id=col><div></div><div></div></div>",
    );
    // El borde del hijo llega a 216x201; su caja de margen mas el relleno, a 120x109.
    assert_eq!(sizes(&mut t, "b"), "216x201");
    assert_eq!(sizes(&mut t, "g"), "216x201");
    // Sin desbordar: la caja de margen del ultimo hijo acaba donde el relleno.
    assert_eq!(t.js("[col.scrollWidth - col.clientWidth, col.scrollHeight - col.clientHeight].join()"), "0,0");
}

#[test]
fn el_desplazamiento_relativo_no_mueve_la_caja_de_margen() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body { margin: 0 } .s { width: 100px; height: 100px; overflow: auto; padding: 10px 5px }
         .s > div { position: relative }</style>
         <div id=v class=s><div style='height: 200px; width: 0; margin-bottom: 50px; top: -1000px'></div></div>
         <div id=e class=s><div style='width: 0; height: 0; left: 500px; top: 300px'></div></div>",
    );
    assert_eq!(t.js("v.scrollHeight"), "270");
    // Una caja vacia desplazada no crea desbordamiento.
    assert_eq!(sizes(&mut t, "e"), "110x120");
}
