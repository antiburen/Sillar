//! `window.find`.
#![forbid(unsafe_code)]

mod common;
use common::*;

const PAGE: &str = "<!DOCTYPE html><style>p{margin:0;height:20px}</style><body><p>uno <b>dos</b> tres</p>\
    <p>Dos cuatro</p><p hidden>oculto dos</p><p style='visibility:hidden'>invisible</p><p>\u{1f600} dos</p>\
    <div style='height:3000px'></div><p>al fondo</p>\
    <details><summary>resumen</summary>plegado</details><select><option>opcion</option></select><textarea>area</textarea>\
    <script>var s = getSelection();\
    const at = () => s.rangeCount ? [s.toString(), s.anchorNode.data, s.anchorOffset, s.focusOffset].join('|') : '-'</script>";

#[test]
fn find_walks_the_matches_from_the_selection() {
    let mut t = Test::scripted();
    t.load(PAGE);
    assert_eq!(t.js("[find.length, find(), find(''), find('nada'), at()].join()"), "0,false,false,false,-");
    assert_eq!(t.js("find('dos') + ' ' + at()"), "true dos|dos|0|3");
    assert_eq!(t.js("find('dos') + ' ' + at()"), "true Dos|Dos cuatro|0|3");
    // Los desplazamientos, en unidades UTF-16.
    assert_eq!(t.js("find('dos') + ' ' + at()"), "true dos|\u{1f600} dos|3|6");
    // Sin pedir la vuelta se queda en la ultima.
    assert_eq!(t.js("find('dos') + ' ' + at()"), "false dos|\u{1f600} dos|3|6");
    assert_eq!(t.js("find('dos', false, false, true) + ' ' + at()"), "true dos|dos|0|3");
    assert_eq!(t.js("find('dos', false, true) + ' ' + at()"), "false dos|dos|0|3");
    assert_eq!(t.js("find('dos', false, true, true) + ' ' + at()"), "true dos|\u{1f600} dos|3|6");
    assert_eq!(t.js("find('dos', false, true) + ' ' + at()"), "true Dos|Dos cuatro|0|3");
}

#[test]
fn find_matches_the_case_and_only_what_is_shown() {
    let mut t = Test::scripted();
    t.load(PAGE);
    assert_eq!(t.js("find('Dos', true) + ' ' + at()"), "true Dos|Dos cuatro|0|3");
    assert_eq!(t.js("s.removeAllRanges(); [find('oculto'), find('invisible'), find('tres Dos')].join()"), "false,false,false");
    // Ni los controles ni lo plegado de un `<details>`, pero si su `<summary>`.
    assert_eq!(t.js("s.removeAllRanges(); [find('plegado'), find('opcion'), find('area'), find('resumen')].join()"), "false,false,false,true");
    // A caballo de dos elementos en linea.
    assert_eq!(t.js("s.removeAllRanges(); find('UNO DOS TRES') + ' ' + s.toString()"), "true uno dos tres");
}

#[test]
fn find_scrolls_to_what_it_selects() {
    let mut t = Test::scripted();
    t.load(PAGE);
    assert_eq!(t.js("find('al fondo') + ''"), "true");
    t.paint();
    t.tick(50);
    assert_eq!(t.js("scrollY > 2000"), "true");
}

/// Miles de coincidencias en un solo nodo grande: las posiciones salen en UTF-16 y en orden.
#[test]
fn find_counts_through_a_large_text_node() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body><pre id=p></pre><script>var s = getSelection(); p.textContent = '\u{1f600}a '.repeat(300000)</script>");
    let ends = "[find('a'), s.anchorOffset, s.focusOffset].join()";
    assert_eq!(t.js(ends), "true,2,3");
    assert_eq!(t.js(ends), "true,6,7");
    assert_eq!(t.js("s.removeAllRanges(); [find('a', false, true), s.anchorOffset, s.focusOffset].join()"), "true,39998,39999");
}
