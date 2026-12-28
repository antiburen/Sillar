//! `line-break` (css-text-3 5.3).
#![forbid(unsafe_code)]

mod common;
use common::*;

/// Si hay salto entre las dos letras de `text`: entonces su anchura minima es la de una sola. No
/// depende de la fuente que haya.
fn breaks(t: &mut Test, text: &str, rule: &str, lang: &str) -> bool {
    let q = format!(
        "{{ const d = document.getElementById('a'); d.lang = '{lang}'; d.textContent = '{text}'; \
           d.style.lineBreak = '{rule}'; d.style.width = 'max-content'; const all = d.offsetWidth; \
           d.style.width = 'min-content'; String(d.offsetWidth < all * 0.75) }}"
    );
    t.js(&q) == "true"
}

#[test]
fn normal_y_loose_dejan_los_saltos_que_strict_prohibe() {
    let mut t = Test::scripted();
    t.load("<div id=a></div>");
    // Cada caso: el texto, la lengua y si parte con `strict`, `normal` y `loose`.
    for (text, lang, expected) in [
        // Un kana pequeno: en cualquier lengua.
        ("\\u6587\\u3041", "de", [false, true, true]),
        // El guion ondulado, solo en chino o japones.
        ("\\u6587\\u301C", "ja", [false, true, true]),
        ("\\u6587\\u301C", "de", [false, false, false]),
        // La marca de repeticion, solo con `loose`.
        ("\\u6587\\u3005", "de", [false, false, true]),
        // Entre dos inseparables.
        ("\\u2026\\u2026", "de", [false, false, true]),
        // El punto centrado y el porcentaje ancho: `loose` en chino o japones.
        ("\\u6587\\u30FB", "zh-Hant", [false, false, true]),
        ("\\u6587\\uFF05", "ja", [false, false, true]),
        ("\\u6587\\u30FB", "de", [false, false, false]),
    ] {
        let got = ["strict", "normal", "loose"].map(|rule| breaks(&mut t, text, rule, lang));
        assert_eq!(got, expected, "{text} {lang}");
    }
}
