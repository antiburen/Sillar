//! La etiqueta flotante: que texto dice la pagina para lo que hay bajo el raton (HTML, «The title
//! attribute» y «advisory information») y cuando lo vuelve a decir.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;

/// Cada caso, en su franja de 40 px: la n-esima (desde 0) queda en y = 40 n + 20.
const STYLE: &str = "<!DOCTYPE html><style>body{margin:0} .f{position:fixed;left:0;width:200px;height:40px;overflow:hidden;margin:0;padding:0;border:0} \
    .f > *{display:block;height:40px}</style>";

fn over(t: &mut Test, strip: i32) -> Option<String> {
    t.move_to(20, 40 * strip + 20);
    t.settle();
    t.host.tips.last().cloned().flatten()
}

fn some(s: &str) -> Option<String> {
    Some(s.to_string())
}

#[test]
fn the_nearest_title_is_said_and_an_empty_one_cuts_it() {
    let mut t = Test::scripted();
    t.load(&format!(
        "{STYLE}\
         <div class=f style=top:0 title='de fuera'><p><abbr>hijo</abbr></p></div>\
         <div class=f style=top:40px title='de fuera'><p title=''>cortado</p></div>\
         <div class=f style=top:80px title='uno&#13;&#10;dos&#13;tres'>lineas</div>\
         <div class=f style=top:120px title='de fuera'><style style=display:block title='hoja'>b {{ }}</style></div>\
         <div class=f style=top:160px><abbr title='Abreviatura entera'>abr.</abbr></div>\
         <svg class=f style=top:200px><g><title> un dibujo </title><rect width=200 height=40 /></g></svg>\
         <svg class=f style=top:240px><a href=#x xlink:title='del enlace'><title>del hijo</title><rect width=200 height=40 /></a></svg>\
         <div class=f style=top:280px title='del anfitrion' id=h></div>\
         <div class=f style=top:320px>sin nada</div>\
         <script>h.attachShadow({{mode: 'open'}}).innerHTML = '<div style=height:40px>sombra</div>'</script>"
    ));
    assert_eq!(over(&mut t, 0), some("de fuera"));
    assert_eq!(over(&mut t, 1), None);
    assert_eq!(over(&mut t, 2), some("uno\ndos\ntres"));
    assert_eq!(over(&mut t, 3), None);
    assert_eq!(over(&mut t, 4), some("Abreviatura entera"));
    assert_eq!(over(&mut t, 5), some("un dibujo"));
    assert_eq!(over(&mut t, 6), some("del enlace"));
    assert_eq!(over(&mut t, 7), some("del anfitrion"));
    assert_eq!(over(&mut t, 8), None);
}

#[test]
fn it_is_said_once_and_again_when_a_script_changes_it() {
    let mut t = Test::scripted();
    let long = "x".repeat(5000);
    t.load(&format!("{STYLE}<div class=f style=top:0 id=a title=uno>a</div><div class=f style=top:40px title='{long}'>b</div>"));
    assert_eq!(over(&mut t, 0), some("uno"));
    let said = t.host.tips.len();
    t.move_to(60, 30).move_to(90, 10).settle();
    assert_eq!(t.host.tips.len(), said, "mismo elemento: no se repite");
    t.js("a.title = 'dos'");
    t.settle();
    assert_eq!(t.host.tips.last(), Some(&some("dos")));
    t.js("a.removeAttribute('title')");
    t.settle();
    assert_eq!(t.host.tips.last(), Some(&None));
    t.js("a.title = 'tres'");
    t.move_to(20, 20).settle();
    assert_eq!(t.host.tips.last(), Some(&some("tres")));
    // Lo que habia debajo se va.
    t.js("a.remove()");
    t.settle();
    assert_eq!(t.host.tips.last(), Some(&None));
    let cut = over(&mut t, 1).unwrap();
    assert_eq!((cut.chars().count(), cut.ends_with('\u{2026}')), (1024, true));
    t.input(InputEvent::MouseLeave);
    assert_eq!(t.host.tips.last(), Some(&None));
}

#[test]
fn controls_without_title_and_blank_frames() {
    let mut t = Test::scripted();
    t.load(&format!(
        "{STYLE}<input class=f style=top:0 required id=r>\
         <input class=f style=top:40px type=file>\
         <input class=f style=top:80px required title=''>\
         <iframe class=f style=top:120px title='del marco' id=m></iframe>\
         <script>m.contentDocument.body.style.margin = 0; m.contentDocument.body.innerHTML = '<div title=dentro style=height:40px>m</div>'</script>"
    ));
    let needed = over(&mut t, 0).expect("el mensaje de validacion");
    assert!(needed == sillar_strings::FORM_REQUIRED.es || needed == sillar_strings::FORM_REQUIRED.en, "{needed}");
    assert_eq!(over(&mut t, 1), some(sillar_strings::FILE_NONE.as_ref()));
    assert_eq!(over(&mut t, 2), None);
    // El `title` del `<iframe>` no entra en su documento.
    assert_eq!(over(&mut t, 3), some("dentro"));
}
