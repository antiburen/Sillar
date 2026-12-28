//! Alineacion de las cajas absolutas (css-align-3, 4.4 y 6; css-position-3, 3.5).
#![forbid(unsafe_code)]

mod common;
use common::*;

fn rect(t: &mut Test, id: &str) -> String {
    t.js(&format!("[{id}.offsetLeft, {id}.offsetTop, {id}.offsetWidth, {id}.offsetHeight].join()"))
}

fn page(css: &str, body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }} .c {{ position: relative; width: 100px; height: 100px }}
         .c > * {{ position: absolute }} {css}</style>{body}"
    ));
    t
}

#[test]
fn lo_que_no_cabe_en_su_hueco_se_mete_en_el_bloque_contenedor() {
    let mut t = page(
        ".c > div { width: 10px; top: 20px; bottom: 10px; align-self: center }",
        "<div class=c><div id=a style='height: 95px'></div></div><div class=c><div id=b style='height: 120px'></div></div>
         <div class=c><div id=u style='height: 95px; align-self: unsafe center'></div></div>
         <div class=c><div id=s style='height: 95px; align-self: safe end'></div></div>
         <div class=c><div id=n style='height: 95px; align-self: start'></div></div>",
    );
    assert_eq!(rect(&mut t, "a"), "0,5,10,95");
    assert_eq!(rect(&mut t, "b"), "0,0,10,120");
    // `unsafe` se sale como dice; `start` se queda donde empieza el hueco.
    assert_eq!(rect(&mut t, "u"), "0,8,10,95");
    assert_eq!(rect(&mut t, "s"), "0,5,10,95");
    assert_eq!(rect(&mut t, "n"), "0,20,10,95");
    assert_eq!(t.js("u.style.alignSelf"), "unsafe center");
}

#[test]
fn self_end_es_el_final_segun_la_caja() {
    let mut t = page(
        ".c > div { width: 10px; height: 10px; inset: 0 }",
        "<div class=c><div id=a style='direction: rtl; justify-self: self-start'></div></div>
         <div class=c><div id=b style='direction: rtl; justify-self: self-end'></div></div>
         <div class=c><div id=l style='justify-self: last baseline'></div></div>",
    );
    assert_eq!(rect(&mut t, "a"), "90,0,10,10");
    assert_eq!(rect(&mut t, "b"), "0,0,10,10");
    assert_eq!(rect(&mut t, "l"), "90,0,10,10");
}

#[test]
fn stretch_estira_lo_reemplazado_y_las_tablas() {
    let mut t = page(
        ".c > * { inset: 0 }",
        "<div class=c><canvas id=a width=10 height=20 style='width: auto; height: auto; justify-self: stretch; align-self: start'></canvas></div>
         <div class=c><canvas id=b width=10 height=20 style='width: auto; height: auto; justify-self: start; align-self: stretch'></canvas></div>
         <div class=c><div id=t style='display: table; justify-self: stretch; align-self: stretch'></div></div>
         <div class=c><canvas id=n width=10 height=20></canvas></div>",
    );
    assert_eq!(rect(&mut t, "a"), "0,0,100,200");
    assert_eq!(rect(&mut t, "b"), "0,0,50,100");
    assert_eq!(rect(&mut t, "t"), "0,0,100,100");
    assert_eq!(rect(&mut t, "n"), "0,0,10,20");
}

#[test]
fn en_la_posicion_estatica_de_un_bloque_vale_justify_self() {
    let mut t = page(
        ".c > div { width: 20px; height: 10px }",
        "<div class=c><div id=a style='justify-self: center'></div></div>
         <div class=c style='direction: rtl'><div id=b style='justify-self: center'></div></div>
         <div class=c style='justify-items: end'><div id=e></div></div>",
    );
    assert_eq!(rect(&mut t, "a"), "40,0,20,10");
    assert_eq!(rect(&mut t, "b"), "40,0,20,10");
    assert_eq!(rect(&mut t, "e"), "80,0,20,10");
}

#[test]
fn un_hueco_negativo_mide_cero_y_los_margenes_auto_del_eje_de_bloque_se_reparten() {
    let mut t = page(
        ".k { width: 20px; height: 20px } .k > div { margin: auto; width: 18px; height: 18px }",
        "<div class='c k'><div id=a style='inset: 8px'></div></div><div class='c k'><div id=b style='inset: 18px'></div></div>",
    );
    assert_eq!(rect(&mut t, "a"), "8,1,18,18");
    assert_eq!(rect(&mut t, "b"), "18,9,18,18");
}
