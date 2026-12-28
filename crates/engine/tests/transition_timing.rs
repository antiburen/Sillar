//! Los bordes del progreso de una transicion (CSS Transitions 1, 3; CSS Easing 1, 2.3): durante el
//! retraso vale el de partida, tambien sin duracion, y al empezar ya manda la curva.
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn sin_duracion_y_con_retraso_se_espera_el_retraso() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>div { opacity: 1; transition: opacity 0s linear 100s, visibility 0s linear 100s }
         .x { opacity: 0; visibility: hidden }</style><div id=a></div>",
    );
    let v = t.js("getComputedStyle(a).opacity; a.className = 'x'; const s = getComputedStyle(a); [s.opacity, s.visibility].join()");
    assert_eq!(v, "1,visible");
    t.tick(101_000);
    assert_eq!(t.js("const c = getComputedStyle(a); [c.opacity, c.visibility].join()"), "0,hidden");
}

#[test]
fn un_salto_al_empezar_se_ve_desde_el_primer_instante() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>div { font-size: 10px; width: 1em; transition: font-size 100s steps(2, start) }
         .x { font-size: 20px } p { opacity: 1; transition: opacity 100s steps(2, start) 50s } p.x { opacity: 0 }</style>
         <div id=a></div><p id=b></p>",
    );
    let v = t.js("getComputedStyle(a).width; getComputedStyle(b).opacity; a.className = b.className = 'x';
         [getComputedStyle(a).width, getComputedStyle(b).opacity].join()");
    assert_eq!(v, "15px,1");
}
