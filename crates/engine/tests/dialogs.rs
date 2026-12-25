//! Dialogos con raton y teclado de verdad.
#![forbid(unsafe_code)]

mod common;
use common::*;

const PAGE: &str = "<!DOCTYPE html><body style='margin:0'>
<button id=behind style='position:absolute;left:0;top:0;width:100px;height:50px'>behind</button>
<dialog id=dl style='position:fixed;left:100px;top:200px;margin:0;width:200px;height:100px'><button id=inside>in</button></dialog>";

#[test]
fn outside_a_modal_dialog_closes_it_only_if_closed_by_any() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.js("dl.showModal(); 0");
    t.click(50, 25);
    assert_eq!(t.js("dl.open"), "true");
    t.js("dl.setAttribute('closedby', 'any'); 0");
    // Dentro de su caja, aunque sea el propio dialogo, no.
    t.click(250, 290);
    assert_eq!(t.js("dl.open"), "true");
    t.click(50, 25);
    assert_eq!(t.js("dl.open"), "false");
}
