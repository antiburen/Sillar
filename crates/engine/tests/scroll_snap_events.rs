//! `scrollsnapchange` y `scrollsnapchanging` (CSS Scroll Snap 2). Como la norma, todo cambio de
//! destino se anuncia antes con `scrollsnapchanging` (Chrome se lo calla al cargar, al quitar o
//! poner `scroll-snap-type` y sin caja), y `SnapEvent` se puede construir.

#![forbid(unsafe_code)]

mod common;

use common::Test;
use sillar_engine::host::{InputEvent, MouseButton};

const PAGE: &str =
    "<!DOCTYPE html><style>.s{width:100px;height:100px;overflow:scroll;scroll-snap-type:y mandatory} .s>div{height:100px;scroll-snap-align:start}</style>
<div class=s id=s><div id=s0></div><div id=s1></div><div id=s2></div><div id=s3></div></div>
<script>
var log = [];
const id = n => n === null ? 'null' : n === undefined ? '-' : n.nodeName === '#document' ? 'document' : n === window ? 'window' : n.id;
const on = (t, name) => t.addEventListener(name, e => log.push(e.type.replace('scroll', '') + ':' + id(e.snapTargetBlock)));
for (const n of ['scrollsnapchange', 'scrollsnapchanging', 'scroll', 'scrollend']) on(s, n);
</script>";

fn turns(t: &mut Test, n: usize, ms: u64) {
    for _ in 0..n {
        t.paint();
        t.tick(ms);
    }
}

/// Lo apuntado desde la ultima vez.
fn take(t: &mut Test) -> String {
    turns(t, 40, 16);
    t.js("log.splice(0).join(' ')")
}

fn loaded() -> Test {
    let mut t = Test::scripted();
    t.load(PAGE);
    t
}

#[test]
fn the_target_is_told_at_first_and_when_it_changes() {
    let mut t = loaded();
    assert_eq!(take(&mut t), "snapchanging:s0 snapchange:s0");
    t.js("s.scrollTo(0, 100)");
    assert_eq!(t.js("log.join()"), "");
    assert_eq!(take(&mut t), "snapchanging:s1 :- snapchange:s1 end:-");
    // Sin cambiar de elemento no hay nada que decir.
    t.js("s.scrollTo(0, 120)");
    assert_eq!(take(&mut t), ":- end:-");
    t.js("s.scrollTo({ top: 300, behavior: 'smooth' })");
    let got = take(&mut t);
    assert!(got.starts_with("snapchanging:s3 :- "), "{got}");
    assert!(got.ends_with(" snapchange:s3 end:-"), "{got}");
    assert_eq!(got.matches("snap").count(), 2, "{got}");
}

#[test]
fn layout_and_style_changes_are_told() {
    let mut t = loaded();
    take(&mut t);
    t.js("s.scrollTo(0, 200)");
    take(&mut t);
    t.js("s2.remove()");
    let got = take(&mut t);
    assert!(got.starts_with("snapchanging:s3 "), "{got}");
    assert!(got.contains(" snapchange:s3"), "{got}");
    // Al quitar el apuntado sigue al que toma su sitio, aunque despues se inserte algo delante.
    t.js("s.prepend(Object.assign(document.createElement('div'), { id: 'antes' }))");
    assert_eq!(take(&mut t), "");
    // Sin ajuste se apunta a nada; al volver, al que este.
    t.js("s.style.scrollSnapType = 'none'");
    assert_eq!(take(&mut t), "snapchanging:null snapchange:null");
    t.js("s.scrollTo(0, 0)");
    assert_eq!(take(&mut t), ":- end:-");
    t.js("s.style.scrollSnapType = 'y mandatory'");
    assert_eq!(take(&mut t), "snapchanging:antes snapchange:antes");
    // Sin caja no se dice nada; al volver a tenerla, otra vez.
    t.js("s.style.display = 'none'");
    assert_eq!(take(&mut t), "");
    t.js("s.style.display = ''");
    assert_eq!(take(&mut t), "snapchanging:antes snapchange:antes");
}

#[test]
fn proximity_far_from_everything_points_at_nothing() {
    let mut t = loaded();
    t.js("s.style.scrollSnapType = 'y proximity'");
    take(&mut t);
    t.js("s.scrollTo(0, 150)");
    assert_eq!(take(&mut t), "snapchanging:null :- snapchange:null end:-");
    t.js("s.scrollTo(0, 190)");
    assert_eq!(take(&mut t), "snapchanging:s2 :- snapchange:s2 end:-");
}

#[test]
fn the_document_is_the_target_and_it_bubbles_to_the_window() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>html{scroll-snap-type:y mandatory} body{margin:0} div{height:900px;scroll-snap-align:start}</style><div id=a></div><div id=b></div>
         <script>var log = []; for (const o of [document, window]) o.addEventListener('scrollsnapchange', e => log.push([e.target.nodeName, e.currentTarget === window, e.bubbles, e.cancelable, e.composed, e.snapTargetBlock.id, e.snapTargetInline].join()));</script>",
    );
    assert_eq!(take(&mut t), "#document,false,true,false,false,a, #document,true,true,false,false,a,");
}

#[test]
fn handlers_interface_and_shadow_trees() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>#o{width:100px;height:100px;overflow:scroll;scroll-snap-type:y mandatory}</style><div id=o><div id=h></div></div>
         <script>h.attachShadow({ mode: 'open' }).innerHTML = '<style>div{height:100px;scroll-snap-align:start}</style><div></div><div></div>';
         var got = []; o.onscrollsnapchange = e => got.push(e.snapTargetBlock.id, String(e), e.isTrusted);</script>",
    );
    turns(&mut t, 5, 16);
    // Lo ajustado esta dentro de una sombra: se ve su anfitrion.
    assert_eq!(t.js("got.join()"), "h,[object SnapEvent],true");
    assert_eq!(t.js("[typeof SnapEvent, SnapEvent.length, Object.getOwnPropertyNames(SnapEvent.prototype).sort().join(), 'onscrollsnapchanging' in window, 'onscrollsnapchange' in Element.prototype].join()"), "function,1,constructor,snapTargetBlock,snapTargetInline,true,false");
    // Construido por un guion da lo que se le dio, tambien lo de dentro de una sombra.
    assert_eq!(
        t.js("const inner = h.shadowRoot.lastChild, made = new SnapEvent('y', { snapTargetBlock: inner, bubbles: true });\
              [made.snapTargetBlock === inner, made.snapTargetInline, made.bubbles, made.isTrusted, new SnapEvent('x').snapTargetBlock].join()"),
        "true,,true,false,"
    );
    assert_eq!(t.js("try { new SnapEvent('y', { snapTargetBlock: 5 }) } catch (e) { e.name }"), "TypeError");
    assert_eq!(
        t.js("try { Object.getOwnPropertyDescriptor(SnapEvent.prototype, 'snapTargetBlock').get.call(new Event('x')) } catch (e) { e.message }"),
        "Illegal invocation"
    );
}

const PANEL: &str = "<!DOCTYPE html><style>body{margin:0} #s{width:100px;height:100px;overflow:scroll;scroll-snap-type:y mandatory} #s>div{height:100px;scroll-snap-align:start}</style>
<div id=s><div id=s0></div><div id=s1></div><div id=s2></div><div id=s3></div></div>
<script>var log = []; for (const n of ['scrollsnapchange', 'scrollsnapchanging']) s.addEventListener(n, e => log.push(e.type.replace('scroll', '') + ':' + e.snapTargetBlock.id));</script>";

#[test]
fn scrolls_that_do_not_go_through_scripts_are_told_too() {
    let mut t = Test::scripted();
    t.load(PANEL);
    take(&mut t);
    // Con la barra se anuncia mientras se arrastra, y el cambio al soltar.
    t.move_to(93, 8);
    t.input(InputEvent::MouseDown { button: MouseButton::Left, x: 93, y: 8, clicks: 1, mods: Default::default() });
    t.input(InputEvent::MouseMove { x: 93, y: 45, left: true, mods: Default::default() });
    let during = take(&mut t);
    assert!(during.starts_with("snapchanging:s") && !during.contains("snapchange:"), "{during}");
    t.input(InputEvent::MouseUp { button: MouseButton::Left, x: 93, y: 45, mods: Default::default() });
    let after = take(&mut t);
    assert_eq!(after.matches("snapchange:").count(), 1, "{after}");
    // `scrollIntoView` no pasa por las posiciones de ajuste del guion.
    t.js("s3.scrollIntoView()");
    assert_eq!(take(&mut t), "snapchanging:s3 snapchange:s3");
    // Y el elemento al que se llego es al que se sigue al cambiar la colocacion.
    t.js("s.prepend(document.createElement('div'))");
    assert_eq!(take(&mut t), "");
    assert_eq!(t.js("s.scrollTop"), "400");
}

#[test]
fn a_snapping_page_nobody_listens_to_settles() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>.s{width:100px;height:100px;overflow:scroll;scroll-snap-type:y mandatory} .s>div{height:100px;scroll-snap-align:start}</style><div class=s><div></div><div></div></div><iframe srcdoc=\"<style>html{scroll-snap-type:y mandatory} div{height:900px;scroll-snap-align:start}</style><div></div>\" sandbox></iframe>");
    turns(&mut t, 10, 16);
    let before = t.host.frames;
    turns(&mut t, 20, 16);
    assert_eq!(t.host.frames, before);
}
