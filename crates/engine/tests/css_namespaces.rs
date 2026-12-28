//! Espacios de nombres en selectores y CSSOM: atributos `p|a` y `*|a`, los prefijos que se vuelven
//! a escribir (CSSOM, "serialize a selector") y el predeterminado (Selectors 4, 5.3).
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn un_atributo_con_espacio_de_nombres_se_elige() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>@namespace xl url(http://www.w3.org/1999/xlink);
         [xl|href] { color: rgb(1, 0, 0) } [*|title] { left: 1px } [|href] { top: 2px }</style>
         <svg><a id=x xlink:href='#1' xlink:title='t'></a><a id=p href='#2'></a></svg>",
    );
    assert_eq!(t.js("[getComputedStyle(x).color, getComputedStyle(p).color].join()"), "rgb(1, 0, 0),rgb(0, 0, 238)");
    assert_eq!(t.js("[getComputedStyle(x).left, getComputedStyle(x).top, getComputedStyle(p).top].join()"), "1px,auto,2px");
    assert_eq!(t.js("[...document.querySelectorAll('a[*|href]')].map(e => e.id).join()"), "x,p");
    assert_eq!(t.js("[...document.querySelectorAll('a[*|href=\"#2\"]')].map(e => e.id).join()"), "p");
    assert_eq!(t.js("try { document.querySelector('[xl|href]') } catch (e) { e.name }"), "SyntaxError");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn el_prefijo_se_escribe_cuando_dice_algo() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style id=s></style><style>@namespace url(urn:otro); div { left: 1px }</style><div id=d></div>
         <script>
         function written(prelude, selector) {
             s.textContent = prelude + selector + ' {}';
             var r = s.sheet.cssRules;
             return r[r.length - 1].selectorText;
         }
         var ns = '@namespace n url(urn:n);';
         var def = '@namespace url(urn:d); @namespace same url(urn:d);' + ns;
         </script>",
    );
    for (prelude, selector, expected) in [
        ("ns", "*|e", "e"),
        ("def", "*|e", "*|e"),
        ("def", "*|*", "*|*"),
        ("def", "*|*.c", "*|*.c"),
        ("ns", "*|*.c", ".c"),
        ("ns", "n|e", "n|e"),
        ("ns", "n|*", "n|*"),
        ("def", "same|e", "e"),
        ("def", "same|*.c", ".c"),
        ("def", "same|*::before", "::before"),
        ("ns", "|*:hover", "|*:hover"),
        ("ns", "*:not(:active)", ":not(:active)"),
        ("ns", "[*|a]", "[*|a]"),
        ("ns", "[n|a='1']", "[n|a=\"1\"]"),
        ("ns", "[|a]", "[a]"),
    ] {
        assert_eq!(t.js(&format!("written({prelude}, `{selector}`)")), expected, "{prelude} {selector}");
    }
    // Un predeterminado que no es el de HTML no elige elementos de HTML.
    assert_eq!(t.js("getComputedStyle(d).left"), "auto");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn selector_text_conoce_los_prefijos_de_su_hoja() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style id=s>@namespace svg url(http://www.w3.org/2000/svg); .a { & svg|b {} }</style>
         <style id=l>@layer a; @namespace b url(c);</style>",
    );
    assert_eq!(t.js("var r = s.sheet.cssRules[1]; r.selectorText = 'svg|*.b'; r.selectorText"), "svg|*.b");
    // Las anidadas se vuelven a leer con el mismo prefijo.
    assert_eq!(t.js("r.cssRules[0].selectorText"), "& svg|b");
    for edit in ["l.sheet.deleteRule(1)", "l.sheet.insertRule('@namespace d url(e);', 1)"] {
        assert_eq!(t.js(&format!("try {{ {edit}; 'ok' }} catch (e) {{ e.name }}")), "InvalidStateError", "{edit}");
    }
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}
