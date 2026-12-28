//! `reading-flow` y `reading-order`: el tabulador sigue el orden de lectura del contenedor.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;

const SHIFT: Modifiers = Modifiers { ctrl: false, shift: true, alt: false, meta: false };

/// Los elementos por los que pasa el tabulador, `n` veces desde el principio.
fn tabs(body: &str, n: usize) -> String {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style>.g {{ display: grid; grid-template-columns: repeat(3, 50px) }}\
.f {{ display: flex; width: 120px }} .f > button {{ width: 60px }}</style><body>{body}\
<script>window.seen = []; addEventListener('focusin', e => seen.push(e.target.id))</script>"
    ));
    for _ in 0..n {
        t.key(Key::Tab);
    }
    let seen = t.js("seen.join(' ')");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    seen
}

fn buttons(styles: &[&str]) -> String {
    styles.iter().zip(["a", "b", "c", "d"]).map(|(s, id)| format!("<button id={id} style='{s}'>{id}</button>")).collect()
}

#[test]
fn grid_values_follow_order_and_cells() {
    let order = buttons(&["order: 2", "", "order: -1"]);
    assert_eq!(tabs(&format!("<div class=g>{order}</div>"), 3), "a b c", "sin reading-flow manda el arbol");
    assert_eq!(tabs(&format!("<div class=g style='reading-flow: grid-order'>{order}</div>"), 3), "c b a");
    let cells = buttons(&["grid-area: 2 / 1", "grid-area: 1 / 2", "grid-area: 1 / 1", "grid-area: 2 / 2"]);
    assert_eq!(tabs(&format!("<div class=g style='reading-flow: grid-rows'>{cells}</div>"), 4), "c b a d");
    assert_eq!(tabs(&format!("<div class=g style='reading-flow: grid-columns'>{cells}</div>"), 4), "c a b d");
    // Fuera de su clase de contenedor no hace nada.
    assert_eq!(tabs(&format!("<div class=f style='reading-flow: grid-order'>{order}</div>"), 3), "a b c");
}

#[test]
fn flex_values_follow_the_flow() {
    let plain = buttons(&["", "", "order: -1"]);
    assert_eq!(tabs(&format!("<div class=f style='reading-flow: flex-flow; flex-direction: row-reverse'>{plain}</div>"), 3), "c a b");
    let items = buttons(&["", "", ""]);
    assert_eq!(tabs(&format!("<div class=f style='reading-flow: flex-visual; flex-direction: row-reverse'>{items}</div>"), 3), "c b a");
    let four = buttons(&["", "", "", ""]);
    // Dos lineas de dos: cada una se lee de izquierda a derecha, y de arriba abajo.
    assert_eq!(tabs(&format!("<div class=f style='reading-flow: flex-visual; flex-flow: row-reverse wrap-reverse'>{four}</div>"), 4), "d c b a");
    assert_eq!(tabs(&format!("<div class=f style='reading-flow: flex-visual; flex-wrap: wrap-reverse'>{four}</div>"), 4), "c d a b");
}

#[test]
fn reading_order_wins_and_each_item_keeps_its_own() {
    let items = buttons(&["reading-order: 1", "reading-order: -1", "position: absolute; top: 200px", ""]);
    assert_eq!(tabs(&format!("<div style='reading-flow: source-order'>{items}</div>"), 4), "b c d a");
    assert_eq!(tabs(&format!("<div class=g style='reading-flow: grid-order'>{items}</div>"), 4), "b d c a");
    // El `tabindex` positivo no adelanta a un hijo del contenedor; lo de cada hijo va junto, y lo
    // de un `display: contents` tambien, con sus hijos en orden entre si.
    let nested = "<button id=first>0</button><div class=g style='reading-flow: grid-order'>\
<div style='order: 2'><button id=c>c</button><button id=b tabindex=3>b</button></div>\
<div style='display: contents'><button id=a tabindex=2>a</button><button id=z style='order: 3'>z</button></div></div>\
<button id=last>9</button>";
    assert_eq!(tabs(nested, 6), "first a z b c last");
    // Hacia atras, el mismo camino al reves; y un `tabindex` negativo solo se salta a si mismo.
    let skip = "<div class=g style='reading-flow: grid-order'><div style='order: 2' tabindex=-1><button id=b>b</button></div><button id=a>a</button></div>";
    assert_eq!(tabs(skip, 2), "a b");
}

#[test]
fn back_and_forth() {
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html><div style='display: grid; reading-flow: grid-order'>{}</div>", buttons(&["order: 2", "order: 3", "order: 1"])));
    let at = |t: &mut Test| t.js("document.activeElement.id");
    t.key(Key::Tab);
    assert_eq!(at(&mut t), "c");
    t.key(Key::Tab);
    t.key(Key::Tab);
    assert_eq!(at(&mut t), "b");
    t.key_with(Key::Tab, SHIFT);
    assert_eq!(at(&mut t), "a");
}
