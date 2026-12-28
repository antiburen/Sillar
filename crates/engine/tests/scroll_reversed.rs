//! En una caja que coloca desde el final (`*-reverse`, `wrap-reverse`), lo que sobresale por el
//! lado en que empieza se alcanza con `scrollLeft`/`scrollTop` negativos (CSS Overflow 3, 2.2).
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::InputEvent;

const PAGE: &str = "<!DOCTYPE html><style>body { margin: 0 } .s { display: flex; width: 100px; height: 100px; overflow: auto; scrollbar-width: none }
    .s > div { flex: 0 0 auto; width: 60px; height: 60px }</style>
    <div id=r class=s style='flex-direction: row-reverse'><div></div><div></div><div id=z></div></div>
    <div id=c class=s style='flex-direction: column-reverse'><div></div><div></div><div></div></div>
    <div id=w class=s style='flex-wrap: wrap-reverse'><div></div><div></div><div></div></div>
    <div id=cw class=s style='flex-flow: column wrap-reverse'><div></div><div></div><div></div></div>
    <div id=x class=s style='flex-direction: row-reverse; direction: rtl'><div></div><div></div><div></div></div>";

fn range(t: &mut Test, id: &str) -> String {
    t.js(&format!(
        "{id}.scrollLeft = -1000; {id}.scrollTop = -1000; var a = [{id}.scrollLeft, {id}.scrollTop];
         {id}.scrollLeft = 1000; {id}.scrollTop = 1000; var b = [{id}.scrollLeft, {id}.scrollTop];
         {id}.scrollTo(0, 0); [{id}.scrollWidth, {id}.scrollHeight, a, b].join()"
    ))
}

#[test]
fn lo_que_sobresale_por_el_comienzo_se_alcanza_con_posiciones_negativas() {
    let mut t = Test::scripted();
    t.load(PAGE);
    assert_eq!(range(&mut t, "r"), "180,100,-80,0,0,0");
    assert_eq!(range(&mut t, "c"), "100,180,0,-80,0,0");
    assert_eq!(range(&mut t, "w"), "100,180,0,-80,0,0");
    assert_eq!(range(&mut t, "cw"), "180,100,-80,0,0,0");
    // De derecha a izquierda, `row-reverse` empieza por la izquierda.
    assert_eq!(range(&mut t, "x"), "180,100,0,0,80,0");
    // El principio se ve sin desplazar y el final al desplazar hasta el.
    assert_eq!(t.js("z.getBoundingClientRect().left"), "-80");
    assert_eq!(t.js("r.scrollLeft = -80; z.getBoundingClientRect().left"), "0");
    assert_eq!(t.js("z.getBoundingClientRect().left; r.scrollLeft = 0; z.scrollIntoView(); r.scrollLeft"), "-80");
}

#[test]
fn la_rueda_y_la_barra_llegan_al_comienzo() {
    let mut t = Test::scripted();
    t.load(PAGE);
    // La caja `c` va de y = 100 a 200.
    t.input(InputEvent::Wheel { x: 50, y: 150, dx: 0.0, dy: 9.0, precise: true, mods: Default::default() });
    t.tick(500);
    assert_eq!(t.js("c.scrollTop"), "-80");
    t.input(InputEvent::Wheel { x: 50, y: 150, dx: 0.0, dy: -9.0, precise: true, mods: Default::default() });
    t.tick(500);
    assert_eq!(t.js("c.scrollTop"), "0");
    // Con barra: aparece aunque lo que sobresale vaya por arriba.
    assert_eq!(t.js("c.style.scrollbarWidth = 'auto'; c.offsetWidth - c.clientWidth > 0"), "true");
}
