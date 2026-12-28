//! `offsetTop` y `offsetLeft` de una caja `position: sticky` dicen donde esta con el desplazamiento
//! de ahora (CSS Position 3, 3.4), igual que `getBoundingClientRect`.
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn offset_top_sigue_a_la_caja_pegada() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body { margin: 0 } #s { position: relative; overflow: auto; width: 100px; height: 100px }
         #s div { height: 200px; width: 50px } #p { position: sticky; top: 20px; bottom: 0; height: 30px !important }</style>
         <div id=s><div></div><div id=p></div><div></div></div>",
    );
    let at = |t: &mut Test, scroll: u32| t.js(&format!("s.scrollTop = {scroll}; p.offsetTop + ' ' + Math.round(p.getBoundingClientRect().top)"));
    // Antes de llegar, pegada abajo; despues de pasar, arriba.
    assert_eq!(at(&mut t, 0), "70 70");
    assert_eq!(at(&mut t, 150), "200 50");
    assert_eq!(at(&mut t, 300), "320 20");
}
