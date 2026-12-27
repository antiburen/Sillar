//! La forma escrita de lo declarado: lo que se lee por el CSSOM frente a lo que se computa. Los
//! textos esperados son los de Chrome.

#![forbid(unsafe_code)]

use sillar_css::{DeclarationBlock, ParseOptions};

fn block(text: &str) -> DeclarationBlock {
    DeclarationBlock::parse(text, &ParseOptions::default())
}

/// `propiedad`, lo escrito y lo que se lee.
const SAME_PROPERTY: &[(&str, &str, &str)] = &[
    // Unidades, numeros y mayusculas.
    ("width", "1in", "1in"),
    ("width", "10q", "10q"),
    ("width", "1.0PT", "1pt"),
    ("width", "10PX", "10px"),
    ("width", "1.50Rem", "1.5rem"),
    ("width", "010VW", "10vw"),
    ("margin-top", "-1pt", "-1pt"),
    ("letter-spacing", "1pt", "1pt"),
    ("stroke-dasharray", "1in, 2pt", "1in, 2pt"),
    ("transition-duration", "200ms", "200ms"),
    ("animation-delay", "0ms", "0ms"),
    ("rotate", "0.5turn", "0.5turn"),
    ("translate", "1in 0px", "1in"),
    // Funciones matematicas simplificadas.
    ("width", "calc(1px + 2px)", "calc(3px)"),
    ("width", "CALC(1in + 2px*3 + 1em)", "calc(1em + 102px)"),
    ("width", "calc(1vw + 1vh + 1px)", "calc(1px + 1vh + 1vw)"),
    ("width", "calc( 2em - 1px - 1px )", "calc(2em - 2px)"),
    ("width", "min(1in, 200px)", "calc(96px)"),
    ("width", "min(1px + 1px, 3em)", "min(2px, 3em)"),
    ("width", "calc(-1px)", "calc(-1px)"),
    ("width", "-webkit-calc(1px)", "calc(1px)"),
    ("font-weight", "calc(400 + 100)", "calc(500)"),
    ("transition-duration", "calc(1s + 200ms)", "calc(1.2s)"),
    // Palabras que se computan como numeros.
    ("font-weight", "BOLD", "bold"),
    ("font-weight", "normal", "normal"),
    ("font-stretch", "semi-expanded", "semi-expanded"),
    ("border-top-width", "thin", "thin"),
    ("outline-width", "thick", "thick"),
    // Valores que se recortan al analizar.
    ("opacity", "2", "2"),
    ("opacity", "-1", "-1"),
    ("opacity", "50%", "0.5"),
    ("opacity", "calc(0.5)", "calc(0.5)"),
    // El orden de lo analizado, con lo escrito.
    ("box-shadow", "1in 1in red", "red 1in 1in"),
    ("box-shadow", "0 0 0 1PT #F00", "rgb(255, 0, 0) 0px 0px 0px 1pt"),
    ("text-shadow", "1in 1pt red", "red 1in 1pt"),
    ("filter", "drop-shadow(1in 1pt red)", "drop-shadow(red 1in 1pt)"),
    ("filter", "brightness(50%) contrast(2)", "brightness(50%) contrast(2)"),
    ("background-image", "linear-gradient(90DEG, red 1in, blue)", "linear-gradient(90deg, red 1in, blue)"),
    ("grid-template-columns", "1in 1fr repeat(2, 1pt)", "1in 1fr repeat(2, 1pt)"),
    // Transformaciones: los argumentos que se dieron.
    ("transform", "SCALE(2)  translate(1in,2px)", "scale(2) translate(1in, 2px)"),
    ("transform", "translateX(1in) rotateZ(1rad) skew(10deg)", "translateX(1in) rotateZ(1rad) skew(10deg)"),
    ("transform", "translate(calc(1in + 1%), 0)", "translate(calc(1% + 96px), 0px)"),
    ("transform", "scale(50%)", "scale(0.5)"),
    ("font-style", "oblique 14deg", "oblique 14deg"),
    // Posiciones.
    ("transform-origin", "top left", "left top"),
    ("transform-origin", "left", "left center"),
    ("transform-origin", "left top 1in", "left top 1in"),
    ("perspective-origin", "top", "center top"),
    ("object-position", "1in 50%", "1in 50%"),
    ("background-position-x", "right 1pt", "right 1pt"),
    // Bordes, que se quedan sin analizar porque se ajustan a la pantalla.
    ("border-top-width", "calc(1pt)", "calc(1.33333px)"),
];

/// Lo escrito (un bloque), la propiedad que se lee y lo que sale.
const READS: &[(&str, &str, &str)] = &[
    ("margin: 1in 2pt", "margin-top", "1in"),
    ("margin: 1in 2pt", "margin-left", "2pt"),
    ("margin: 1in 2pt", "margin", "1in 2pt"),
    // Cada lado con su tramo, aunque valgan lo mismo.
    ("margin: 96px 1in", "margin-top", "96px"),
    ("margin: 96px 1in", "margin-right", "1in"),
    ("margin: 96px 1in", "margin", "96px 1in"),
    ("margin: 1px 1in 96px 2pt", "margin", "1px 1in 96px 2pt"),
    ("margin: calc(1in) auto", "margin", "calc(96px) auto"),
    ("margin: 1em 1PT", "margin-top", "1em"),
    ("margin: 1em 1PT", "margin-right", "1pt"),
    ("margin: 1em 1PT", "margin", "1em 1pt"),
    ("padding: 1in", "padding-bottom", "1in"),
    ("inset: 1in auto", "inset", "1in auto"),
    ("gap: 1in 2pt", "column-gap", "2pt"),
    ("gap: 1pc", "gap", "1pc"),
    ("border: thin solid", "border-left-width", "thin"),
    ("border: thin solid", "border", "thin solid"),
    ("border: #F00 1in dashed", "border-top-width", "1in"),
    ("border: 1pt solid red", "border-bottom-width", "1pt"),
    ("border: 1pt solid red", "border-bottom-color", "red"),
    ("border: 1em SOLID #F00", "border-top-color", "rgb(255, 0, 0)"),
    ("border: 1em SOLID #F00", "border-top-style", "solid"),
    ("border: 1px solid ButtonText", "border-top-color", "buttontext"),
    ("font: bold 1em Arial", "font-weight", "bold"),
    ("margin: 1EM AUTO", "margin-left", "auto"),
    ("border-top: 1in dotted", "border-top", "1in dotted"),
    ("border-width: thin thick", "border-width", "thin thick"),
    ("border-radius: 1in / 2pt", "border-top-left-radius", "1in 2pt"),
    ("border-radius: 1in / 2pt", "border-radius", "1in / 2pt"),
    ("font: bold 12pt/1.50 Arial", "font-weight", "bold"),
    ("font: bold 12pt/1.50 Arial", "font-size", "12pt"),
    ("font: bold 12pt/1.50 Arial", "font", "bold 12pt / 1.5 Arial"),
    ("font: condensed 16px serif", "font-stretch", "condensed"),
    ("background: url(a.png) left top / 1in no-repeat red", "background-position-x", "left"),
    ("background: url(a.png) left top / 1in no-repeat red", "background-position", "left top"),
    ("background-position: top left", "background-position", "left top"),
    ("background-position: center", "background-position", "center center"),
    ("background-position: right 10px bottom 1in", "background-position", "right 10px bottom 1in"),
    ("background-position: right 10px bottom 1in", "background-position-y", "bottom 1in"),
    ("background-position: 1in 2pt, left top", "background-position", "1in 2pt, left top"),
    ("flex: 1 1 1in", "flex-basis", "1in"),
    ("flex: 1 1 1in", "flex", "1 1 1in"),
    ("transition: opacity 200ms ease 1S", "transition-duration", "200ms"),
    ("transition: opacity 200ms ease 1S", "transition-delay", "1s"),
    ("animation: foo 200ms", "animation-duration", "200ms"),
];

#[test]
fn a_declared_value_reads_as_it_was_written() {
    let mut wrong = Vec::new();
    for &(name, written, expected) in SAME_PROPERTY {
        let got = block(&format!("{name}: {written}")).property_value(name);
        if got != expected {
            wrong.push(format!("{name}: {written} -> {got:?}, not {expected:?}"));
        }
    }
    for &(text, name, expected) in READS {
        let got = block(text).property_value(name);
        if got != expected {
            wrong.push(format!("{text} [{name}] -> {got:?}, not {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn reading_the_text_back_gives_the_same_block_and_the_same_text() {
    let single = SAME_PROPERTY.iter().map(|&(n, w, _)| format!("{n}: {w}"));
    for text in single.chain(READS.iter().map(|r| r.0.to_string())) {
        let first = block(&text);
        let serialized = first.css_text();
        let second = block(&serialized);
        assert_eq!(second.css_text(), serialized, "{text}");
        for i in 0..first.len() {
            let name = first.item(i).unwrap();
            assert_eq!(second.property_value(&name), first.property_value(&name), "{text}: {serialized}: {name}");
        }
    }
}

#[test]
fn how_it_was_written_does_not_make_two_blocks_different() {
    for (a, b) in [
        ("width: 1in", "width: 96px"),
        ("font-weight: bold", "font-weight: 700"),
        ("margin: 1in 2pt", "margin: 96px 2.6666667px"),
        ("transform: scale(2)", "transform: scale(2, 2)"),
        ("width: calc(1px + 2px)", "width: 3px"),
    ] {
        assert_eq!(block(a), block(b), "{a} / {b}");
        assert_ne!(block(a).css_text(), block(b).css_text(), "{a} / {b}");
    }
    // Lo que se escribe despues sustituye tambien la forma, aunque valga lo mismo.
    let mut b = block("width: 96px");
    assert!(b.set_property("width", "1in", false, &ParseOptions::default()));
    assert_eq!(b.css_text(), "width: 1in;");
}

#[test]
fn variables_and_custom_properties_read_as_before() {
    let b = block("--x:  1IN  BOLD; width: var(--x, 1IN); margin: var(--y, 1PT)");
    assert_eq!(b.property_value("--x"), "1IN  BOLD");
    assert_eq!(b.property_value("width"), "var(--x, 1IN)");
    assert_eq!(b.property_value("margin"), "var(--y, 1PT)");
    assert_eq!(b.property_value("margin-top"), "");
}
