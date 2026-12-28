//! `sibling-index()` en lo que anima la pagina: los fotogramas ya resueltos se vuelven a calcular
//! cuando cambian los hermanos.
#![forbid(unsafe_code)]

mod common;
use common::*;

const PAGE: &str = "<!DOCTYPE html><style>\
@keyframes w { from, to { width: calc(10px * sibling-index()) } }\
#b { animation: w 100s infinite }\
</style><ul><li></li><li id=b></li></ul>";

#[test]
fn keyframes_recount_when_siblings_change() {
    let mut t = Test::scripted();
    t.load(PAGE);
    let width = "getComputedStyle(b).width";
    t.settle().tick(100);
    assert_eq!(t.js(width), "20px");
    t.js("b.parentNode.prepend(document.createElement('li')); 0");
    t.settle().tick(100);
    assert_eq!(t.js(width), "30px");
    t.js("b.parentNode.firstChild.remove(); b.previousElementSibling.remove(); 0");
    t.settle().tick(100);
    assert_eq!(t.js(width), "10px");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}
