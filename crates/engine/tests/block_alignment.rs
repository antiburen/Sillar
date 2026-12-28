//! `align-content` y `justify-self` en bloques (css-align-3, 5.1.1 y 6.1).
#![forbid(unsafe_code)]

mod common;
use common::*;

fn rect(t: &mut Test, id: &str) -> String {
    t.js(&format!("[{id}.offsetLeft, {id}.offsetTop, {id}.offsetWidth, {id}.offsetHeight].join()"))
}

fn page(css: &str, body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html><style>body {{ margin: 0 }} .c {{ position: relative; width: 100px; height: 100px }} {css}</style>{body}"));
    t
}

#[test]
fn align_content_mueve_el_contenido_de_un_bloque() {
    let mut t = page(
        ".c > div { height: 20px }",
        "<div class=c style='align-content: center'><div id=a style='margin-top: 10px'></div></div>
         <div class=c style='align-content: end'><div id=b></div><div id=o style='position: absolute; width: 1px'></div></div>
         <div class=c style='align-content: center; height: 10px'><div id=u></div></div>
         <div class=c style='align-content: safe center; height: 10px'><div id=s></div></div>
         <div class=c style='align-content: center; height: 10px; overflow: hidden'><div id=h></div></div>",
    );
    // El margen del hijo se queda dentro: la caja tiene contexto de formato propio.
    assert_eq!(rect(&mut t, "a"), "0,45,100,20");
    assert_eq!(rect(&mut t, "b"), "0,80,100,20");
    // La posicion estatica sigue al contenido.
    assert_eq!(rect(&mut t, "o"), "0,100,1,20");
    // Sin `safe` se sale por los dos lados; con desplazamiento no se perderia nada.
    assert_eq!(t.js("u.offsetTop"), "-5");
    assert_eq!(t.js("s.offsetTop"), "0");
    assert_eq!(t.js("h.offsetTop"), "0");
}

#[test]
fn align_content_manda_sobre_vertical_align_en_una_celda() {
    let mut t = page(
        "table { border-spacing: 0 } td { height: 100px; padding: 0; position: relative } div { height: 20px; width: 20px }",
        "<table><tr><td style='align-content: start'><div id=a></div></td><td style='align-content: end'><div id=b></div></td>
         <td><div id=m></div></td></tr></table>",
    );
    assert_eq!(t.js("[a.offsetTop, b.offsetTop, m.offsetTop].join()"), "0,80,40");
}

#[test]
fn justify_self_encoge_y_alinea_un_bloque() {
    let mut t = page(
        ".c > div::before { content: ''; display: block; width: 20px; height: 10px }",
        "<div class=c><div id=a style='justify-self: center'></div><div id=b style='justify-self: end'></div>
         <div id=m style='justify-self: end; margin-right: auto'></div></div>
         <div class=c style='justify-items: center'><div id=i></div><div id=w style='width: 40px'></div>
         <div id=f style='display: flow-root; justify-self: right'></div></div>",
    );
    assert_eq!(rect(&mut t, "a"), "40,0,20,10");
    assert_eq!(rect(&mut t, "b"), "80,10,20,10");
    // Los margenes `auto` van antes.
    assert_eq!(rect(&mut t, "m"), "0,20,20,10");
    assert_eq!(t.js("[i.offsetLeft, i.offsetWidth, w.offsetLeft, f.offsetLeft, f.offsetWidth].join()"), "40,20,30,80,20");
}
