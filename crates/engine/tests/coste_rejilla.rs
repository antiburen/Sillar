//! Rejillas hechas para que colocarlas cueste sin tope: lo que lo corta.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// Mil pistas por elemento sin fin serian gigas: la rejilla implicita acaba en una linea.
#[test]
fn the_implicit_grid_has_a_last_line() {
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html><div id=g style='display:grid'>{}</div>", "<b style='grid-row:span 100000'></b>".repeat(300)));
    assert_eq!(t.js("getComputedStyle(g).gridTemplateRows.split(' ').length"), "262144");
}

/// Los elementos de varias pistas cuentan para los tamanos hasta un total: con pocos, todos; con
/// miles que abarcan mil filas, los que pasan no las hacen crecer.
#[test]
fn spanning_items_size_tracks_up_to_a_total() {
    let grid = |id: &str, n: usize| {
        let same = "<b style='grid-area:1/1/span 1000'></b>".repeat(n);
        format!("<div id={id} style='display:grid'>{same}<b style='grid-area:1/1/span 1000;height:5000px'></b></div>")
    };
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html>{}{}", grid("few", 100), grid("many", 1100)));
    assert_eq!(t.js("few.offsetHeight"), "5000");
    assert_eq!(t.js("many.offsetHeight"), "0");
}
