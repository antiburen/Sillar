//! La abreviatura `font`: a que fuente se refieren sus partes.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// `id tamano interlineado` de cada elemento de `ids`, separados por `|`.
fn sizes(t: &mut Test, ids: &str) -> String {
    t.js(&format!(
        "'{ids}'.split(' ').map(i => {{ const s = getComputedStyle(document.getElementById(i)); \
         return i + ' ' + s.fontSize + ' ' + s.lineHeight }}).join('|')"
    ))
}

/// css-inline-3 4.2: los `%` y `em` de `line-height` se refieren al tamano de fuente del propio
/// elemento, tambien cuando llegan dentro de `font`.
#[test]
fn el_interlineado_de_font_se_mide_con_la_fuente_propia() {
    let mut t = Test::scripted();
    t.load(
        "<style>#a{font:32px/150% serif} #b{font:32px/2em serif} #c{font:2em/1.5em serif} \
         #d{font:32px/var(--l, 150%) serif}</style><div id=a>x</div><div id=b>x</div><div id=c>x</div><div id=d>x</div>",
    );
    assert_eq!(sizes(&mut t, "a b c d"), "a 32px 48px|b 32px 64px|c 32px 48px|d 32px 48px");
}

/// Una palabra de tamano dentro de `font` usa el predeterminado de la familia que la propia
/// abreviatura pone, como `font-size` con `font-family`.
#[test]
fn una_palabra_de_tamano_en_font_mira_la_familia_propia() {
    let mut t = Test::scripted();
    t.load(
        "<div id=a style='font: xx-large monospace'>x</div>\
         <div id=b style='font-family: monospace; font-size: xx-large'>x</div>",
    );
    assert_eq!(sizes(&mut t, "a b"), "a 26px normal|b 26px normal");
}

/// CSSOM 6.7.2 y css-fonts-4 2.7: `font` se lee en el orden de la gramatica y sin lo que dice
/// `normal`, aunque dependa de la fuente o de la pantalla y se guarde sin analizar.
#[test]
fn font_se_lee_en_orden_canonico() {
    let mut t = Test::scripted();
    t.load("<div id=a></div>");
    let read = |t: &mut Test, v: &str| t.js(&format!("{{ const s = document.getElementById('a').style; s.font = '{v}'; s.font }}"));
    for (written, canonical) in [
        ("normal medium/normal sans-serif", "medium sans-serif"),
        ("bold small-caps italic normal medium/normal fantasy", "italic small-caps bold medium fantasy"),
        ("normal normal small-caps 20%/1.2 serif", "small-caps 20% / 1.2 serif"),
        ("12px/150% Foo Bar, serif", "12px / 150% Foo Bar, serif"),
        ("caption", "caption"),
    ] {
        assert_eq!(read(&mut t, written), canonical, "{written}");
    }
}

/// css-fonts-4 2.7: `font` devuelve a su valor inicial lo que no sabe escribir, y con algo de eso
/// puesto despues no se puede leer.
#[test]
fn font_reinicia_lo_que_no_escribe() {
    let mut t = Test::scripted();
    t.load(
        "<style>#a{font-kerning:none; font-feature-settings:'tnum'; font-variation-settings:'wght' 500; \
         font-optical-sizing:none; font:12px serif}</style><div id=a>x</div>",
    );
    let q = "{ const s = getComputedStyle(document.getElementById('a')); \
             [s.fontKerning, s.fontFeatureSettings, s.fontVariationSettings, s.fontOpticalSizing, s.font].join('|') }";
    assert_eq!(t.js(q), "auto|normal|normal|auto|12px serif");
    assert_eq!(t.js("{ const e = document.getElementById('a'); e.style.fontKerning = 'none'; getComputedStyle(e).font }"), "");
    assert_eq!(
        t.js("{ const e = document.getElementById('a'); e.style.fontKerning = ''; e.style.fontVariantCaps = 'all-small-caps'; getComputedStyle(e).font }"),
        ""
    );
}
