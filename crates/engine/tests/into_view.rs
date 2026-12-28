//! `scrollIntoView` y `scroll-behavior` (CSSOM View, "scroll a target into view" y "perform a
//! scroll").
#![forbid(unsafe_code)]

mod common;
use common::*;

const BOXES: &str = "body { margin: 0; height: 3000px }
    .port { width: 300px; height: 300px; overflow: hidden }
    .board { width: 1000px; height: 1000px; position: relative }
    .cell { width: 100px; height: 100px; position: absolute; left: 400px; top: 500px }";

fn page(body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html><style>{BOXES}</style>{body}"));
    turn(&mut t);
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    t
}

fn turn(t: &mut Test) {
    for _ in 0..3 {
        t.tick(200);
        t.paint();
    }
}

fn run(t: &mut Test, code: &str) -> String {
    let out = t.js(code);
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    out
}

/// Donde queda `s` tras llevar `e` a la vista con `how`, empezando desde arriba a la izquierda.
fn shown(t: &mut Test, how: &str) -> String {
    run(t, &format!("s.scrollTo(0, 0); e.scrollIntoView({how}); s.scrollLeft + ' ' + s.scrollTop"))
}

#[test]
fn coloca_los_dos_ejes_como_se_pide() {
    let mut t = page("<div id=s class=port><div class=board><div id=e class=cell></div></div></div>");
    assert_eq!(shown(&mut t, "{ block: 'start', inline: 'start' }"), "400 500");
    assert_eq!(shown(&mut t, "{ block: 'center', inline: 'center' }"), "300 400");
    assert_eq!(shown(&mut t, "{ block: 'end', inline: 'end' }"), "200 300");
    // Sin argumento, `null` y `{}`: el bloque al principio y en linea lo mas cerca.
    for how in ["", "true", "null", "undefined", "{}"] {
        assert_eq!(shown(&mut t, how), "200 500", "{how}");
    }
    assert_eq!(shown(&mut t, "false"), "200 300");
}

#[test]
fn en_derecha_a_izquierda_el_principio_es_la_derecha() {
    let mut t = page("<div id=s class=port dir=rtl><div class=board><div id=e class=cell></div></div></div>");
    // El tablero sobresale por la izquierda (-700..300) y la celda va de -300 a -200.
    assert_eq!(shown(&mut t, "{ block: 'start', inline: 'start' }"), "-500 500");
    assert_eq!(shown(&mut t, "{ block: 'start', inline: 'end' }"), "-300 500");
}

#[test]
fn lo_que_ya_cubre_la_zona_no_se_mueve() {
    let mut t = page("<div id=s class=port><div class=board><div id=e class=cell style='left:0;top:0;width:600px;height:600px'></div></div></div>");
    assert_eq!(run(&mut t, "s.scrollTo(100, 100); e.scrollIntoView({ block: 'nearest', inline: 'nearest' }); s.scrollLeft + ' ' + s.scrollTop"), "100 100");
}

#[test]
fn llega_al_contenedor_desde_dentro_de_una_sombra() {
    let mut t = page("<div id=s class=port><div class=board><div id=h class=cell></div></div></div>");
    let top = run(&mut t, "const r = h.attachShadow({ mode: 'open' }); r.innerHTML = '<p>x</p>'; r.firstChild.scrollIntoView(); s.scrollTop");
    assert_ne!(top, "0");
}

#[test]
fn lo_fijo_no_desplaza_el_documento() {
    let mut t = page("<div id=e style='position:fixed;top:2000px;width:10px;height:10px'></div>");
    assert_eq!(run(&mut t, "e.scrollIntoView(); scrollY"), "0");
}

#[test]
fn scroll_behavior_smooth_vale_para_los_scripts_y_los_fragmentos() {
    let mut t = page(
        "<style>html, .port { scroll-behavior: smooth }</style>
         <div id=s class=port><div class=board><div id=e class=cell></div></div></div><div style='height:1000px'></div><p id=f>f</p>",
    );
    for (start, read) in [("s.scrollTop = 100", "s.scrollTop"), ("s.scrollTo({ top: 100 })", "s.scrollTop"), ("e.scrollIntoView()", "s.scrollTop")] {
        run(&mut t, "s.scrollTo({ top: 0, left: 0, behavior: 'instant' })");
        assert_eq!(run(&mut t, &format!("{start}; {read}")), "0", "{start}");
        turn(&mut t);
        assert_ne!(run(&mut t, read), "0", "{start}");
    }
    // `instant` manda sobre el CSS.
    assert_eq!(run(&mut t, "s.scrollTo({ top: 7, behavior: 'instant' }); s.scrollTop"), "7");
    run(&mut t, "scrollTo({ top: 0, behavior: 'instant' })");
    assert_eq!(run(&mut t, "location.hash = 'f'; scrollY"), "0");
    turn(&mut t);
    assert_ne!(run(&mut t, "scrollY"), "0");
}

#[test]
fn lo_que_no_es_del_tipo_pedido_se_rechaza() {
    // Devuelven promesa segun su IDL: el `TypeError` llega rechazado y el guion sigue.
    let mut t = page("<div id=s class=port></div>");
    run(&mut t, "var got = []");
    for code in [
        "scrollTo(1)",
        "s.scroll('x')",
        "s.scrollBy(true)",
        "s.scrollTo({ behavior: 'x' })",
        "s.scrollIntoView({ block: 'x' })",
        "s.scrollIntoView({ inline: 'x' })",
    ] {
        run(&mut t, &format!("{code}.catch(e => got.push(e.name))"));
    }
    assert_eq!(run(&mut t, "String(got)"), ["TypeError"; 6].join(","));
    assert_eq!(run(&mut t, "s.scrollTo(); s.scrollTo(null); s.scrollTo(1, 2, 3); 'bien'"), "bien");
}

/// En un contenedor que crece al reves lo de arriba esta en posiciones negativas: el de fuera
/// cuenta con lo que el de dentro aun tiene que recorrer.
#[test]
fn el_suave_cuenta_con_un_contenedor_al_reves() {
    let mut t = page(
        "<div style='height:1000px'></div>
         <div id=s class=port style='display:flex;flex-direction:column-reverse'>
         <div style='flex:none;height:300px'></div><div style='flex:none;height:300px'></div><div id=e style='flex:none;height:300px'></div></div>",
    );
    run(&mut t, "e.scrollIntoView({ behavior: 'smooth' })");
    for _ in 0..5 {
        turn(&mut t);
    }
    assert_eq!(run(&mut t, "[s.scrollTop, scrollY, e.getBoundingClientRect().top].join()"), "-600,1000,0");
}
