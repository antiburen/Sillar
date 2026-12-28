//! `display: none` y `content-visibility: hidden` en una transicion `allow-discrete`: lo que
//! entra o sale se ve mientras dure (CSS Display 4, 2.9).
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn lo_que_sale_se_ve_hasta_el_final_y_lo_que_entra_desde_el_principio() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>div { transition: display 100s linear, content-visibility 100s linear; transition-behavior: allow-discrete }
         #a { transition-delay: -30s } #b { transition-delay: -70s } .off { display: none } #c.off { display: block; content-visibility: hidden }</style>
         <div id=a></div><div id=b></div><div id=in class=off></div><div id=c></div>",
    );
    let now = "[a, b, document.getElementById('in')].map(e => getComputedStyle(e).display).join()";
    // Sale: a los 30 y a los 70 de 100 sigue viendose.
    assert_eq!(t.js(&format!("getComputedStyle(a).display; a.className = b.className = 'off'; {now}")), "block,block,none");
    // Entra: visible desde el primer momento.
    assert_eq!(
        t.js(&format!("getComputedStyle(document.getElementById('in')).display; document.getElementById('in').className = ''; {now}")),
        "block,block,block"
    );
    assert_eq!(t.js("getComputedStyle(c).contentVisibility; c.className = 'off'; getComputedStyle(c).contentVisibility"), "visible");
}
