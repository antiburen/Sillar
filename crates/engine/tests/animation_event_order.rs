//! Orden de los avisos de animaciones y transiciones (Web Animations 1, "update animations and
//! send events"): por el momento en que tocaban y, a la vez, por orden de arbol.
#![forbid(unsafe_code)]

mod common;
use common::*;

const LOG: &str = "const log = []; for (const t of ['animationstart', 'animationiteration', 'animationend', 'transitionend'])
    document.addEventListener(t, e => log.push((e.target.id || '?') + (e.pseudoElement || '') + ' ' + (e.propertyName || e.type.slice(9))));";

#[test]
fn los_que_tocan_a_la_vez_van_en_orden_de_arbol() {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style>@keyframes k {{ to {{ opacity: 0 }} }} li, li::before, li::marker, li::after {{ animation: k 100s }}
         li::before, li::after {{ content: 'x' }} p {{ width: 5px; height: 5px; transition: width 1s, opacity 1s, height 1s, color 1s }}
         .x {{ width: 10px; height: 10px; opacity: 0; color: red }}</style><script>{LOG}</script>
         <ul><li id=a><ul><li id=b></li></ul></li></ul><p id=c></p><p id=d></p>"
    ));
    t.tick(20);
    assert_eq!(t.js("log.join()"), "a start,a::marker start,a::before start,a::after start,b start,b::marker start,b::before start,b::after start");
    t.js("log.length = 0; getComputedStyle(c).width; getComputedStyle(d).width; d.className = 'x'; c.className = 'x'");
    t.tick(2000);
    t.tick(20);
    assert_eq!(t.js("log.join()"), "c color,c height,c opacity,c width,d color,d height,d opacity,d width");
}

#[test]
fn entre_elementos_manda_el_momento() {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style>@keyframes k {{ to {{ opacity: 0 }} }} #a {{ animation: k 3s 4 }} #b {{ animation: k 2s }}</style>
         <script>{LOG}</script><div id=a></div><div id=b></div>"
    ));
    t.tick(20);
    t.js("log.length = 0");
    t.tick(3500);
    t.tick(20);
    assert_eq!(t.js("log.join()"), "b end,a iteration");
}

#[test]
fn las_de_un_arbol_de_sombra_van_con_su_anfitrion() {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style>@keyframes k {{ to {{ opacity: 0 }} }} #h, #c, #z {{ animation: k 100s }}</style><script>{LOG}</script>
         <div id=h><template shadowrootmode=open><style>@keyframes k {{ to {{ opacity: 0 }} }} p {{ animation: k 100s }}</style>
         <p id=s></p><slot></slot></template><b id=c></b></div><div id=z></div>
         <script>h.shadowRoot.addEventListener('animationstart', e => e.target.id == 's' && log.push('s start'))</script>"
    ));
    t.tick(20);
    assert_eq!(t.js("log.join()"), "h start,s start,c start,z start");
}

#[test]
fn un_retraso_negativo_de_varias_vueltas_solo_avisa_del_comienzo() {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style>@keyframes k {{ to {{ opacity: 0 }} }} #a {{ animation: k 10s -25s infinite }}</style>
         <script>{LOG}</script><div id=a></div>"
    ));
    t.tick(20);
    t.tick(20);
    assert_eq!(t.js("log.join()"), "a start");
    t.tick(6000);
    t.tick(20);
    assert_eq!(t.js("log.join()"), "a start,a iteration");
}
