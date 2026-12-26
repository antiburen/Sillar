//! Lo que va dentro de un `<template>` (o de una sombra, para lo que solo rige en el arbol del
//! documento) no actua sobre la pagina.
#![forbid(unsafe_code)]

mod common;
use common::*;

const TEMPLATES: &str = "<!DOCTYPE html><head><template><title>plantilla</title><base href=/otra/ target=_blank>
    <meta http-equiv=refresh content='0;url=/r.html'><style>#a{color:red}</style><link rel=stylesheet href=h.css></template>
    <title>pagina</title></head><body><p id=a>x<p id=b>y<p id=c>z
    <template><div><template><style>#b{color:red}</style><title>anidada</title></template></div><img src=i.png>
    <svg><style>#c{color:red}</style></svg><style>body{margin-left:77px}</style></template>
    <div id=h><template shadowrootmode=open><style>:host{color:green}</style><slot></slot><template><style>:host{color:red!important}</style></template></template>s</div>";

#[test]
fn lo_de_una_plantilla_no_se_aplica_al_analizar() {
    for mut t in [Test::new(), Test::scripted()] {
        t.load(TEMPLATES);
        for id in ["a", "b", "c"] {
            assert_eq!(t.style(id, "color"), "rgb(0, 0, 0)", "{id}");
        }
        assert_eq!(t.style("h", "color"), "rgb(0, 128, 0)");
        assert_eq!(t.rect("a")[0], 8.0);
        t.tick(2000);
        assert_eq!(t.host.titles, ["pagina"]);
        assert!(t.urls().is_empty(), "{:?}", t.urls());
        assert!(t.host.navigations.is_empty());
    }
}

#[test]
fn una_plantilla_no_crea_hojas_y_su_contenido_si_al_pasar_al_documento() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><template id=t><style>#a{color:red}</style></template><p id=a>x");
    let got = t.js("var s = t.content.firstChild; [document.styleSheets.length, s.sheet, document.title, document.baseURI].join()");
    assert_eq!(got, "0,,,https://example.test/dir/page.html");
    assert_eq!(t.js("document.body.append(t.content.cloneNode(true)); document.styleSheets.length"), "1");
    assert_eq!(t.style("a", "color"), "rgb(255, 0, 0)");
}

#[test]
fn en_xhtml_tampoco() {
    let mut t = Test::scripted();
    let page = "<html xmlns='http://www.w3.org/1999/xhtml'><head><template><title>x</title><style>#a{color:red}</style></template></head><body><p id='a'>x</p></body></html>";
    t.load_as("https://example.test/x.xhtml", "application/xhtml+xml", page.as_bytes());
    assert_eq!(t.style("a", "color"), "rgb(0, 0, 0)");
    assert_eq!(t.js("document.styleSheets.length"), "0");
    assert!(t.host.titles.iter().all(|x| x != "x"), "{:?}", t.host.titles);
}

#[test]
fn en_una_sombra_no_rigen_titulo_base_ni_meta() {
    const INSIDE: &str = "<title>sombra</title><base href=/otra/><meta http-equiv=refresh content='0;url=/r.html'><meta name=referrer content=no-referrer>";
    for attach in [false, true] {
        let mut t = Test::scripted();
        if attach {
            t.load("<!DOCTYPE html><div id=h></div>");
            t.js(&format!("h.attachShadow({{mode: 'open'}}).innerHTML = \"{INSIDE}\"; 0"));
        } else {
            t.load(&format!("<!DOCTYPE html><div id=h><template shadowrootmode=open>{INSIDE}</template></div>"));
        }
        t.tick(2000);
        assert_eq!(t.js("[document.title, document.baseURI].join()"), ",https://example.test/dir/page.html");
        assert!(t.host.titles.iter().all(|x| x != "sombra"), "{:?}", t.host.titles);
        assert!(t.host.navigations.is_empty(), "{:?}", t.host.navigations);
    }
}
