//! Como se leen los degradados (css-images-4).
#![forbid(unsafe_code)]

mod common;
use common::*;

fn read(t: &mut Test, value: &str) -> String {
    t.js(&format!("{{ const s = document.getElementById('a').style; s.backgroundImage = ''; s.backgroundImage = '{value}'; s.backgroundImage }}"))
}

/// El metodo de mezcla solo se calla si es el que habria sin decir nada: `oklab` con algun color
/// de la sintaxis nueva y `srgb` si son todos de la antigua.
#[test]
fn el_metodo_de_mezcla_solo_se_calla_si_es_el_de_por_omision() {
    let mut t = Test::scripted();
    t.load("<div id=a></div>");
    for (written, expected) in [
        ("linear-gradient(color(srgb 1 0 0), blue)", "linear-gradient(color(srgb 1 0 0), blue)"),
        ("linear-gradient(in oklab, color(srgb 1 0 0), blue)", "linear-gradient(color(srgb 1 0 0), blue)"),
        // Callarlo aqui cambiaria la mezcla.
        ("linear-gradient(in srgb, color(srgb 1 0 0), blue)", "linear-gradient(in srgb, color(srgb 1 0 0), blue)"),
        ("linear-gradient(to right in oklab, red, blue)", "linear-gradient(to right in oklab, red, blue)"),
        ("linear-gradient(in srgb, red, blue)", "linear-gradient(red, blue)"),
        ("linear-gradient(in xyz, red, blue)", "linear-gradient(in xyz-d65, red, blue)"),
    ] {
        assert_eq!(read(&mut t, written), expected, "{written}");
    }
}

/// Un degradado de un solo color vale, y se pinta de ese color.
#[test]
fn un_degradado_de_un_solo_color_vale() {
    let mut t = Test::scripted();
    t.load("<div id=a style='width:50px;height:50px'></div>");
    for one in ["linear-gradient(red)", "radial-gradient(red 20%)", "conic-gradient(red)"] {
        assert_eq!(read(&mut t, one), one);
    }
    assert_eq!(read(&mut t, "linear-gradient(red, 50%)"), "");
}
