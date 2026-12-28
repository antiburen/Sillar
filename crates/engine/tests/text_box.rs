//! `text-box-trim` y `text-box-edge`: las lineas de los extremos de un bloque se recortan hasta
//! las metricas de la fuente.
#![forbid(unsafe_code)]

mod common;
use common::*;

const PAGE: &str = "<!DOCTYPE html><style>\
body { margin: 0; font-size: 40px; line-height: 100px }\
div.t { text-box: trim-both cap alphabetic }\
#cap { height: 1cap; line-height: 0 }\
</style>\
<div id=plain>a<br>b</div>\
<div id=both class=t>a<br>b</div>\
<div id=start class=t style='text-box-trim: trim-start'>a</div>\
<div id=end class=t style='text-box-trim: trim-end'>a</div>\
<div id=nested class=t><div></div><div id=first>a</div><div id=last>b</div></div>\
<div id=padded class=t><div style='padding: 1px 0'>a</div></div>\
<div id=flex class=t style='display: flex'><div>a</div></div>\
<div id=empty class=t></div>\
<div id=cap></div>";

#[test]
fn first_and_last_lines_are_trimmed_to_the_font_metrics() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.settle().tick(16);
    let h = |t: &mut Test, id: &str| t.js(&format!("{id}.getBoundingClientRect().height")).parse::<f32>().unwrap();
    let cap = h(&mut t, "cap");
    // Cada borde se ajusta a la rejilla de 1/64 por su lado.
    let near = |a: f32, b: f32| assert!((a - b).abs() < 0.05, "{a} {b}");
    assert!(cap > 20.0 && cap < 35.0, "{cap}");
    assert_eq!(h(&mut t, "plain"), 200.0);
    // Entre la primera linea base y la ultima hay un interlineado.
    near(h(&mut t, "both"), 100.0 + cap);
    let (start, end) = (h(&mut t, "start"), h(&mut t, "end"));
    assert!(start < 100.0 && end < 100.0, "{start} {end}");
    near(start + end, 100.0 + cap);
    near(h(&mut t, "nested"), 100.0 + cap);
    let sum = h(&mut t, "first") + h(&mut t, "last");
    near(sum, 100.0 + cap);
    assert_eq!(h(&mut t, "padded"), 102.0, "con relleno en medio no hay efecto");
    assert_eq!(h(&mut t, "flex"), 100.0, "no pasa a los elementos flexibles");
    assert_eq!(h(&mut t, "empty"), 0.0);
    assert_eq!(t.js("getComputedStyle(both).textBox"), "cap alphabetic");
    assert_eq!(t.js("getComputedStyle(first).textBoxEdge"), "cap alphabetic", "se hereda");
    assert_eq!(t.js("getComputedStyle(first).textBoxTrim"), "none", "no se hereda");
    // Al cambiarlo se vuelve a medir, tambien lo de dentro.
    t.js("nested.style.textBoxTrim = 'none'; 0");
    t.settle().tick(16);
    assert_eq!(h(&mut t, "nested"), 200.0);
    t.js("nested.style.textBoxTrim = ''; nested.prepend(document.createElement('p')); nested.firstChild.style.margin = 0; nested.firstChild.textContent = 'c'; 0");
    t.settle().tick(16);
    assert_eq!(h(&mut t, "first"), 100.0, "ya no es la primera");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn an_inline_box_is_trimmed_without_moving_the_line() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>body { margin: 0; font-size: 40px; line-height: 100px } span { text-box: ex alphabetic }</style><div id=d><span id=s>a</span> <span id=n style='text-box-trim: none'>a</span></div>");
    t.settle().tick(16);
    let h = |t: &mut Test, id: &str| t.js(&format!("{id}.getBoundingClientRect().height")).parse::<f32>().unwrap();
    let (s, n, d) = (h(&mut t, "s"), h(&mut t, "n"), h(&mut t, "d"));
    assert!(s > 10.0 && s < 30.0 && n > 40.0, "{s} {n}");
    assert_eq!(d, 100.0);
}

#[test]
fn values_are_parsed_and_serialized() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><div id=d></div>");
    let set = |t: &mut Test, value: &str| t.js(&format!("d.style.textBox = ''; d.style.textBox = '{value}'; d.style.textBox"));
    assert_eq!(set(&mut t, "normal"), "normal");
    assert_eq!(set(&mut t, "text"), "text");
    assert_eq!(set(&mut t, "auto"), "trim-both");
    assert_eq!(set(&mut t, "none text text"), "none text");
    assert_eq!(set(&mut t, "cap text trim-end"), "trim-end cap");
    assert_eq!(set(&mut t, "leading"), "");
    assert_eq!(set(&mut t, "alphabetic text"), "");
    assert_eq!(t.js("[CSS.supports('text-box', 'trim-both cap alphabetic'), CSS.supports('text-box-edge', 'leading')].join()"), "true,false");
}
