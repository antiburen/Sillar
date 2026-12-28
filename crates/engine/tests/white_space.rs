//! La abreviatura `white-space` (css-text-4 3).
#![forbid(unsafe_code)]

mod common;
use common::*;

/// Admite sus dos partes en cualquier orden y se lee con la palabra de CSS 2 si la hay, y si no
/// con lo que no es inicial.
#[test]
fn white_space_admite_sus_partes_y_se_lee_corta() {
    let mut t = Test::scripted();
    t.load("<div id=a></div>");
    for (written, expected) in [
        ("wrap collapse", "normal|collapse|wrap"),
        ("nowrap preserve", "pre|preserve|nowrap"),
        ("preserve", "pre-wrap|preserve|wrap"),
        ("collapse nowrap", "nowrap|collapse|nowrap"),
        ("wrap preserve-breaks", "pre-line|preserve-breaks|wrap"),
        ("break-spaces wrap", "break-spaces|break-spaces|wrap"),
        ("nowrap preserve-breaks", "preserve-breaks nowrap|preserve-breaks|nowrap"),
        ("normal nowrap", "||"),
        ("wrap nowrap", "||"),
        ("balance", "||"),
    ] {
        let got = t.js(&format!(
            "{{ const e = document.getElementById('a'); e.style.cssText = ''; e.style.whiteSpace = '{written}'; \
             const s = e.style; [s.whiteSpace, s.whiteSpaceCollapse, s.textWrapMode].join('|') }}"
        ));
        assert_eq!(got, expected, "{written}");
    }
    let computed = "{ const e = document.getElementById('a'); e.style.whiteSpace = 'preserve-breaks nowrap'; getComputedStyle(e).whiteSpace }";
    assert_eq!(t.js(computed), "preserve-breaks nowrap");
}
