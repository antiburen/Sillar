//! El estado de visibilidad es el de la pestana; que un marco no se muestre solo le quita
//! fotogramas, y del todo nada mas al de otro origen.
#![forbid(unsafe_code)]

mod common;

use common::Test;
use sillar_engine::host::FrameOptions;

// La animacion sin fin no despierta a quien no se pinta.
const PAGE: &str = "<!DOCTYPE html><style>@keyframes s { to { opacity: 0.5 } } #b { animation: s 1s infinite }</style>
<body style='margin:0'><div id=a style='width:50px;height:20px'></div><div id=b></div><script>
var frames_ = 0, timers = 0, changes = 0, told = [];
document.addEventListener('visibilitychange', () => changes++);
new ResizeObserver(() => told.push('ro')).observe(a);
new IntersectionObserver(() => told.push('io')).observe(a);
requestAnimationFrame(() => requestAnimationFrame(() => frames_++));
setTimeout(() => timers++, 0);
</script>";

/// Un marco que su documento no muestra, con la pestana a la vista.
fn unseen(origin: &str) -> Test {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    let frame = FrameOptions { depth: 1, origin: origin.into(), ancestor_origins: vec!["https://padre.test".into()], ..Default::default() };
    t.page.set_frame(frame);
    t.page.set_background(false);
    t.page.set_visibility(&mut t.host, false, false);
    t.load(PAGE);
    for _ in 0..8 {
        t.tick(50);
    }
    t
}

const STATE: &str = "[document.visibilityState, document.hidden, frames_, timers, changes, told.sort().join('+')].join(' ')";

#[test]
fn a_frame_of_the_tab_origin_that_is_not_shown_keeps_its_frames_and_then_rests() {
    let mut t = unseen("https://padre.test");
    // `IntersectionObserver` espera a que quien lo contiene diga donde queda.
    assert_eq!(t.js(STATE), "visible false 1 1 0 ro");
    // Sin nada que hacer no pide despertar.
    for _ in 0..3 {
        t.tick(200);
    }
    assert_eq!(t.page.tick(&mut t.host, t.now), None);
}

#[test]
fn a_foreign_frame_that_is_not_shown_has_no_frames_but_is_not_hidden() {
    let mut t = unseen("https://hijo.test");
    // Sus temporizadores van como en una pestana de fondo: a los 400 ms el de 0 sigue esperando.
    assert_eq!(t.js(STATE), "visible false 0 0 0 ");
    t.tick(700);
    assert_eq!(t.js(STATE), "visible false 0 1 0 ");
    // Al mostrarse llega todo lo que esperaba.
    t.page.set_visibility(&mut t.host, true, false);
    for _ in 0..4 {
        t.tick(50);
        t.paint();
    }
    assert_eq!(t.js(STATE), "visible false 1 1 0 ro");
}

/// Quien lo contiene puede darle otro tamano con el documento ya cargado: sigue siendo ajeno.
#[test]
fn a_foreign_frame_that_changes_size_is_still_foreign() {
    let mut t = unseen("https://hijo.test");
    t.page.resize(&mut t.host, 90, 70, 1.0);
    for _ in 0..8 {
        t.tick(50);
    }
    assert_eq!(t.js("frames_"), "0");
    // Tampoco se queda con el foco ni sabe cuanto mide la pestana.
    t.page.set_visibility(&mut t.host, true, false);
    t.js("var i = document.createElement('input'); i.autofocus = true; document.body.append(i);
        var root = 'nada'; new IntersectionObserver(e => root = String(e[0].rootBounds)).observe(a)");
    for _ in 0..8 {
        t.tick(50);
        t.paint();
    }
    assert_eq!(t.js("[frames_, document.activeElement.tagName].join(' ')"), "1 BODY");
    assert_ne!(t.js("root"), "[object DOMRect]");
}

#[test]
fn the_tab_state_reaches_every_document_of_the_tab() {
    let mut t = Test::scripted();
    t.page.set_visible(&mut t.host, false);
    t.load(
        "<!DOCTYPE html><body><script>
        var changes = 0;
        document.addEventListener('visibilitychange', () => changes++);
        const f = document.createElement('iframe');
        document.body.append(f);
        var inner = [];
        f.contentDocument.addEventListener('visibilitychange', () => inner.push(f.contentDocument.visibilityState));
        </script>",
    );
    // Cargado en una pestana de fondo, nace oculto y sin avisar; el documento en blanco igual.
    assert_eq!(t.js("[document.visibilityState, f.contentDocument.visibilityState, changes].join(' ')"), "hidden hidden 0");
    t.page.set_visible(&mut t.host, true);
    assert_eq!(t.js("[document.visibilityState, f.contentDocument.visibilityState, changes, inner].join(' ')"), "visible visible 1 visible");
}

/// Como en Chrome, las animaciones de un marco sin mostrar siguen su reloj y avisan.
#[test]
fn animations_of_a_frame_that_is_not_shown_still_end() {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    let frame = FrameOptions { depth: 1, origin: "https://padre.test".into(), ancestor_origins: vec!["https://padre.test".into()], ..Default::default() };
    t.page.set_frame(frame);
    t.page.set_background(false);
    t.page.set_visibility(&mut t.host, false, false);
    t.load(
        "<!DOCTYPE html><style>@keyframes g { to { opacity: 0 } } #a.on { animation: g 100ms; } #b { transition: opacity 100ms; }</style>
        <div id=a></div><div id=b></div><script>
        var told = [];
        a.addEventListener('animationend', () => told.push('animacion'));
        b.addEventListener('transitionend', () => told.push('transicion'));
        requestAnimationFrame(() => requestAnimationFrame(() => { a.className = 'on'; b.style.opacity = 0; }));
        </script>",
    );
    for _ in 0..12 {
        t.tick(100);
    }
    assert_eq!(t.js("told.sort().join()"), "animacion,transicion");
}
