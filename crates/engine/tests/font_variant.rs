//! `font-variant-ligatures`, `-numeric`, `-east-asian` y la abreviatura `font-variant`.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// css-fonts-4 6.4 a 6.10: la abreviatura reparte las palabras, se lee en orden y rechaza las
/// repetidas de un grupo y lo que no hay.
#[test]
fn font_variant_reparte_y_se_lee_en_orden() {
    let mut t = Test::scripted();
    t.load("<div id=a></div>");
    let read = |t: &mut Test, v: &str| {
        t.js(&format!(
            "{{ const s = document.getElementById('a').style; s.cssText = ''; s.fontVariant = '{v}'; \
             [s.fontVariant, s.fontVariantLigatures, s.fontVariantNumeric, s.fontVariantEastAsian].join('|') }}"
        ))
    };
    assert_eq!(
        read(&mut t, "tabular-nums small-caps no-common-ligatures"),
        "no-common-ligatures small-caps tabular-nums|no-common-ligatures|tabular-nums|normal"
    );
    assert_eq!(read(&mut t, "ruby jis78 slashed-zero lining-nums"), "lining-nums slashed-zero jis78 ruby|normal|lining-nums slashed-zero|jis78 ruby");
    assert_eq!(read(&mut t, "none"), "none|none|normal|normal");
    assert_eq!(read(&mut t, "normal"), "normal|normal|normal|normal");
    for wrong in ["lining-nums oldstyle-nums", "normal tabular-nums", "none ruby", "sub", "historical-forms"] {
        assert_eq!(read(&mut t, wrong), "|||", "{wrong}");
    }
}

/// Se heredan, `font` las devuelve a `normal` (css-fonts-4 2.7) y los numeros de las vinetas van
/// con cifras de ancho fijo (css-lists-3, hoja del navegador).
#[test]
fn font_variant_se_hereda_font_lo_reinicia_y_las_vinetas_son_tabulares() {
    let mut t = Test::scripted();
    t.load(
        "<div style='font-variant: tabular-nums no-contextual'><span id=a>1</span><span id=b style='font:12px serif'>1</span></div>\
         <ol><li id=c>x</li></ol>",
    );
    let q = |id: &str, pseudo: &str| {
        format!("{{ const s = getComputedStyle(document.getElementById('{id}'){pseudo}); s.fontVariantNumeric + '|' + s.fontVariantLigatures }}")
    };
    assert_eq!(t.js(&q("a", "")), "tabular-nums|no-contextual");
    assert_eq!(t.js(&q("b", "")), "normal|normal");
    assert_eq!(t.js(&q("c", ", '::marker'")), "tabular-nums|normal");
}
