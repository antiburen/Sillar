//! Lo que dos valores de una propiedad dan a medio camino (Web Animations 1, "animation of
//! specific properties"), leido con `getComputedStyle`.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// `mid(propiedad, de, a, progreso)`: la curva `linear()` constante fija el progreso.
const PAGE: &str = "<!DOCTYPE html><style>#t { color: rgb(1, 2, 3) }</style><div id=t></div><script>
    function mid(prop, from, to, p, how) {
        var a = t.animate({ [prop]: [from, to] }, { duration: 1000, easing: `linear(${p}, ${p})`, composite: how || 'replace' });
        a.pause();
        a.currentTime = 500;
        var v = getComputedStyle(t)[prop];
        a.cancel();
        return v;
    }
</script>";

fn check(cases: &[(&str, &str)]) {
    let mut t = Test::scripted();
    t.load(PAGE);
    for (call, expected) in cases {
        assert_eq!(&t.js(call), expected, "{call}");
    }
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn los_tipos_con_palabras_clave_se_interpolan_por_su_numero() {
    check(&[
        ("mid('tabSize', '0', '10', 0.3)", "3"),
        ("mid('fontStyle', 'normal', 'oblique 10deg', 0.5)", "oblique 5deg"),
        ("mid('fontStyle', 'italic', 'normal', 0.3)", "italic"),
        ("mid('fontVariationSettings', '\"wght\" 100', '\"wght\" 200', 0.5)", "\"wght\" 150"),
        ("mid('fontFeatureSettings', '\"ss01\" 1', '\"ss01\" 3', 0.25)", "\"ss01\" 1"),
        ("mid('textSizeAdjust', '50%', '150%', 0.5)", "100%"),
        ("mid('clip', 'rect(0px, 10px, 10px, 0px)', 'rect(10px, 20px, 20px, 10px)', 0.5)", "rect(5px, 15px, 15px, 5px)"),
        ("mid('verticalAlign', 'baseline', '10px', 0.5)", "5px"),
        ("mid('aspectRatio', 'auto 1 / 1', 'auto 4 / 1', 0.5)", "auto 2 / 1"),
        // `normal` en los huecos es discreto; en `letter-spacing` es un cero.
        ("mid('columnGap', 'normal', '20px', 0.3)", "normal"),
        ("mid('columnGap', 'normal', '20px', 0.6)", "20px"),
        ("mid('letterSpacing', 'normal', '10px', 0)", "normal"),
        ("mid('letterSpacing', 'normal', '10px', 0.5)", "5px"),
    ]);
}

#[test]
fn las_capas_de_distinto_largo_se_repiten_hasta_coincidir() {
    check(&[
        ("mid('backgroundPositionX', '0px, 10px', '10px, 20px, 30px', 0.5)", "5px, 15px, 15px, 10px, 10px, 20px"),
        ("mid('backgroundSize', '0px 0px, contain', '10px 10px, contain', 0.5)", "5px 5px, contain"),
        // Al pasarse de los extremos no salen tamanos negativos.
        ("mid('backgroundSize', '0px 0px', '10px 10px', -0.5)", "0px 0px"),
    ]);
}

#[test]
fn los_enteros_y_las_longitudes_que_no_admiten_menos_se_recortan() {
    check(&[("mid('widows', '10', '20', -3)", "1"), ("mid('columnCount', '10', '1', 3)", "1"), ("mid('tabSize', '0', '10', -1)", "0")]);
}

#[test]
fn las_pistas_de_rejilla_se_interpolan_y_se_suman_una_a_una() {
    check(&[
        // Los nombres de linea no cuentan para emparejar; `auto` con `fr` es discreto solo en su pista.
        ("mid('gridTemplateColumns', '1fr [a] 1fr', '3fr auto', 0.25)", "1.5fr [a] 1fr"),
        ("mid('gridTemplateColumns', '100px 10px', '200px 30px', 0.5, 'replace')", "150px 20px"),
    ]);
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><div id=t style='grid-template-columns: 50px 10px'></div>");
    let added = "t.animate({ gridTemplateColumns: ['100px 100px', '100px 100px'] }, { duration: 1000, composite: 'add', fill: 'both' });
                 getComputedStyle(t).gridTemplateColumns";
    assert_eq!(t.js(added), "150px 110px");
}
