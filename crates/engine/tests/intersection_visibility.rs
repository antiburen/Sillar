//! `IntersectionObserver` con `trackVisibility` y `delay`: `isVisible` solo cuando el elemento se
//! ve sin dudas.
#![forbid(unsafe_code)]

mod common;

use common::Test;
use sillar_webapi::ScreenInfo;

/// Un objetivo de 100x100 y sitio para estropearle la vista.
const PAGE: &str = "<!DOCTYPE html><body style='margin:0'>\
<style>#a { transform-origin: 0 0 } #t { width: 100px; height: 100px; background: green } #o { width: 100px; height: 100px; background: blue }</style>\
<div id=a><div id=w><div id=t></div></div></div><div id=o></div>";

fn load(html: &str) -> Test {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.load(html);
    t.js("var el = id => document.getElementById(id), seen = [];
          var io = new IntersectionObserver(l => l.forEach(e => seen.push(e.isVisible)), { trackVisibility: true, delay: 100 });
          io.observe(el('t')); 0");
    wait(&mut t);
    t
}

/// Deja pasar el `delay` y los fotogramas, pintando como un anfitrion.
fn wait(t: &mut Test) {
    for _ in 0..6 {
        t.tick(50);
        t.paint();
    }
}

/// Aplica `change` y devuelve lo que se informa a partir de entonces.
fn after(t: &mut Test, change: &str) -> String {
    t.js(&format!("seen.length = 0; {change}; 0"));
    wait(t);
    t.js("seen.join()")
}

#[test]
fn attributes_and_minimum_delay() {
    let mut t = load(PAGE);
    assert_eq!(t.js("[io.delay, io.trackVisibility, seen.join()].join(' ')"), "100 true true");
    assert_eq!(
        t.js("var f = () => {}; [{}, { delay: 7 }, { trackVisibility: true }, { trackVisibility: true, delay: 250 }, { trackVisibility: true, delay: -5 }]
              .map(o => { const i = new IntersectionObserver(f, o); return i.delay + ':' + i.trackVisibility; }).join(' ')"),
        "0:false 7:false 100:true 250:true 100:true"
    );
    // Sin pedirlo, `isVisible` es siempre falso.
    assert_eq!(after(&mut t, "new IntersectionObserver(l => seen.push('plain ' + l[0].isVisible)).observe(el('t'))"), "plain false");
}

#[test]
fn anything_painted_on_top_hides_the_target() {
    let mut t = load(PAGE);
    for (change, seen) in [
        // Encima, aunque sea por 10 px.
        ("el('o').style.marginTop = '-10px'", "false"),
        // Lo que no se pinta no tapa.
        ("el('o').style.opacity = '0'", "true"),
        ("el('o').style.opacity = ''", "false"),
        ("el('o').style.visibility = 'hidden'", "true"),
        ("el('o').style.visibility = ''; el('o').style.marginTop = ''", ""),
        // Solo tocarse por un borde no es taparse; una sombra que llega, si.
        ("el('o').style.boxShadow = '0 -5px 0 red'", "false"),
        ("el('o').style.boxShadow = ''", "true"),
        ("el('o').style.outline = '3px solid red'", "false"),
        ("el('o').style.outline = ''", "true"),
        // Una capa sin fondo y sin eventos tambien tapa.
        ("el('a').insertAdjacentHTML('afterend', '<div id=g style=\"position:fixed;inset:0;pointer-events:none\"></div>')", "false"),
        ("el('g').remove()", "true"),
        // Debajo no tapa.
        (
            "el('a').insertAdjacentHTML('beforebegin', '<div style=\"position:absolute;left:0;top:0;width:500px;height:500px;z-index:-1;background:red\"></div>')",
            "",
        ),
    ] {
        assert_eq!(after(&mut t, change), seen, "{change}");
    }
}

#[test]
fn effects_and_transforms_on_the_target_or_its_ancestors() {
    let mut t = load(PAGE);
    for (id, property, value, visible) in [
        ("w", "opacity", "0.99", false),
        ("t", "opacity", "0.5", false),
        ("a", "filter", "grayscale(50%)", false),
        ("a", "mixBlendMode", "multiply", false),
        ("t", "clipPath", "circle(10px)", false),
        ("a", "maskImage", "linear-gradient(black, transparent)", false),
        ("a", "transform", "translate(3px, 4px)", true),
        ("a", "transform", "translate3d(3px, 0, 0)", true),
        ("a", "transform", "translateZ(5px)", false),
        ("a", "transform", "scale(1.5)", true),
        ("a", "transform", "scale(0.9)", false),
        ("a", "transform", "scale(2, 1)", false),
        ("a", "transform", "rotate(3deg)", false),
        ("a", "transform", "skew(5deg)", false),
        ("t", "scale", "0.5", false),
        ("t", "visibility", "hidden", false),
    ] {
        // Con el objetivo al final, lo que lo agranda no se sale sobre nadie.
        let got = after(&mut t, &format!("el('o').hidden = true; el('{id}').style.{property} = '{value}'"));
        assert_eq!(got, if visible { "" } else { "false" }, "{id}.{property} = {value}");
        let back = after(&mut t, &format!("el('{id}').style.{property} = ''"));
        assert_eq!(back, if visible { "" } else { "true" }, "sin {id}.{property} = {value}");
    }
}

#[test]
fn an_element_out_of_the_screen_or_out_of_view_is_not_visible() {
    let mut t = load(PAGE);
    let rect = |x, y, width, height| sillar_webapi::Rect { x, y, width, height };
    let screen = rect(0.0, 0.0, 1920.0, 1080.0);
    // La ventana asoma por abajo: del viewport (en y = 1040) solo caben 40 px sobre la pantalla.
    let at = |y: f64| ScreenInfo { screen, avail: screen, window: rect(100.0, y - 40.0, 900.0, 700.0), view: rect(100.0, y, 800.0, 600.0), zoom: 0.0 };
    for (y, seen) in [(1040.0, "false"), (100.0, "true")] {
        t.page.set_screen(&mut t.host, at(y));
        assert_eq!(after(&mut t, "el('o').hidden = !el('o').hidden"), seen, "viewport en y = {y}");
    }
    // Fuera del viewport tampoco.
    assert_eq!(after(&mut t, "el('a').style.marginTop = '2000px'"), "false");
}

#[test]
fn what_falls_under_the_scrollbars_of_the_viewport_is_not_on_top_of_anything() {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.page.resize(&mut t.host, 300, 150, 1.0);
    // Mas ancho y mas alto que el viewport: asoma por debajo de las dos barras.
    t.load("<!DOCTYPE html><div id=t style='width: 300px; height: 150px'></div>");
    t.js("var seen = []; new IntersectionObserver(l => l.forEach(e => seen.push(e.isVisible, e.intersectionRect.width < 300)),
          { trackVisibility: true }).observe(document.getElementById('t')); 0");
    wait(&mut t);
    assert_eq!(t.js("seen.join()"), "true,true");
}

#[test]
fn many_observers_of_one_element_are_answered_as_one() {
    // Lo pintado despues y al lado obliga a mirarlo; repetido por cada observador pasaria del
    // tope de comprobaciones y los ultimos se darian por tapados.
    let dots: String = (0..2500).map(|i| format!("<i style='left: {}px; top: {}px'></i>", 101 + i % 50 * 2, i / 50 * 2)).collect();
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.load(&format!(
        "<!DOCTYPE html><body style='margin:0'><style>i {{ position: absolute; width: 1px; height: 1px; background: red }}</style>\
         <div id=t style='width: 100px; height: 100px; background: green'></div>{dots}"
    ));
    t.js("var seen = []; for (let i = 0; i < 2000; i++) new IntersectionObserver(l => l.forEach(e => seen.push(e.isVisible)),
          { trackVisibility: true }).observe(document.getElementById('t')); 0");
    wait(&mut t);
    assert_eq!(t.js("seen.length + ' ' + seen.filter(v => v).length"), "2000 2000");
}

#[test]
fn delay_spaces_the_notifications_and_wakes_the_page() {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.load("<!DOCTYPE html><body style='margin:0'><div id=a style='height:10px'></div>");
    t.js("var seen = []; new IntersectionObserver(l => seen.push(l[0].isIntersecting), { delay: 500 }).observe(document.getElementById('a')); 0");
    t.tick(50);
    assert_eq!(t.js("seen.join()"), "true");
    t.js("document.getElementById('a').style.marginTop = '2000px'; 0");
    t.tick(50);
    t.paint();
    t.tick(50);
    assert_eq!(t.js("seen.join()"), "true", "aun no pasaron 500 ms");
    // Sin mas actividad, la pagina pide volver cuando toca, y entonces avisa.
    for _ in 0..20 {
        let Some(wake) = t.page.tick(&mut t.host, t.now) else { break };
        t.now = wake.max(t.now);
    }
    assert_eq!(t.js("seen.join()"), "true,false");
}

#[test]
fn many_targets_are_checked_in_one_pass() {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    let boxes = "<div class=b></div>".repeat(1000);
    t.load(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0; width: 800px }} .b {{ float: left; width: 16px; height: 16px; background: green }}</style>{boxes}"
    ));
    t.js("var seen = [], visible = new Map(); var io = new IntersectionObserver(l => l.forEach(e => visible.set(e.target, e.isVisible)), { trackVisibility: true });
          for (const b of document.querySelectorAll('.b')) io.observe(b); 0");
    wait(&mut t);
    assert_eq!(t.js("[...visible.values()].filter(Boolean).length + ' ' + visible.size"), "1000 1000");
    assert_eq!(after(&mut t, "document.body.insertAdjacentHTML('beforeend', '<div style=\"position:fixed;left:0;top:0;width:40px;height:10px\"></div>')"), "");
    assert_eq!(t.js("[...visible.values()].filter(v => !v).length"), "3");
}
