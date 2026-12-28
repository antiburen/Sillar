//! `min-height` y `max-height` con una palabra clave de contenido miden lo que el contenido (CSS
//! Sizing 3, 3.2).
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn los_limites_de_alto_por_contenido_valen_lo_que_el_contenido() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body { margin: 0; font-size: 10px; line-height: 10px } div > i { display: block; height: 30px }
         .low { height: 0 } .tall { height: 100px } .col { display: flex; flex-direction: column; height: 10px }</style>
         <div id=a class=low style='min-height: min-content'><i></i></div>
         <div id=b class=tall style='max-height: max-content'><i></i></div>
         <div id=c class=low style='min-height: fit-content; float: left; width: 9px'><i></i></div>
         <div id=d class=low style='min-height: max-content; position: absolute'><i></i></div>
         <div class=tall style='max-height: fit-content; min-height: 50px' id=e><i></i></div>
         <div class=col><div id=f class=low style='min-height: min-content'><i></i></div></div>
         <div class=col style='height: 300px'><div id=g style='flex: 1 0 auto; max-height: min-content'><i></i></div></div>",
    );
    for (id, h) in [("a", 30), ("b", 30), ("c", 30), ("d", 30), ("e", 50), ("f", 30), ("g", 30)] {
        assert_eq!(t.js(&format!("{id}.offsetHeight")), h.to_string(), "{id}");
    }
}
