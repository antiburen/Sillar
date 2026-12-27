//! Las sugerencias de un `<input list>`: se hace con el raton y el teclado lo que hace una persona
//! y se mira lo que la pagina ve. Lo desplegado no es del documento: ni las teclas que usa ni el
//! raton sobre ello le llegan.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;

/// El campo ocupa de (10, 10) a (210, 30) y cada fila mide 24 px: la primera, de 31 a 55.
const FIELD: &str = "<style>body{margin:0;font:16px/20px sans-serif} #d,#p{position:absolute;left:10px;width:200px;height:20px;\
    margin:0;padding:0;border:0;font:inherit} #d{top:10px} #p{top:200px} #under{position:absolute;left:0;top:30px;width:300px;height:150px}</style>\
    <form id=f action=/s><input id=d name=d list=l autocomplete=off><datalist id=l><option value=manzana label='Fruta roja'>\
    <option value=mango><option value=pera></datalist></form><div id=under></div><input id=p>";
const FIRST: (i32, i32) = (50, 43);
const SECOND: (i32, i32) = (50, 67);

/// Una pagina que anota lo que oye: `tipo:id`, con la tecla y la clase de los `input`.
fn page(body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html>{body}<script>window.log = []; for (const k of 'keydown keyup input change mousedown mouseup mousemove click submit'.split(' ')) \
         addEventListener(k, e => {{ log.push(k + ':' + (e.target.id || e.target.localName) + (e.key ? '/' + e.key : '') + (e.inputType ? '/' + e.inputType : '')); \
         if (k === 'submit') e.preventDefault() }}, true)</script>"
    ));
    t
}

fn heard(t: &mut Test) -> String {
    t.settle();
    t.js("log.splice(0).filter(l => !l.startsWith('mousemove')).join(' ')")
}

/// Pulsa el campo y escribe `typed`.
fn typed(typed: &str) -> Test {
    let mut t = page(FIELD);
    t.click_on("d");
    t.text(typed);
    heard(&mut t);
    t
}

#[test]
fn the_arrows_and_enter_choose_and_the_page_sees_only_the_value() {
    let mut t = typed("man");
    t.key(Key::Down).key(Key::Down).key(Key::Enter);
    assert_eq!(heard(&mut t), "input:d/insertReplacementText change:d");
    assert_eq!(t.value("d"), "mango");
    // Cerrada, Intro es de la pagina y envia.
    t.key(Key::Enter);
    let after = heard(&mut t);
    assert!(after.contains("keydown:d/Enter") && after.contains("submit:f"), "{after}");
}

#[test]
fn escape_closes_without_choosing() {
    let mut t = typed("man");
    t.key(Key::Down).key(Key::Escape);
    assert_eq!(heard(&mut t), "");
    assert_eq!(t.value("d"), "man");
    t.key(Key::Escape);
    assert_eq!(heard(&mut t), "keydown:d/Escape keyup:d/Escape");
    // La flecha las vuelve a abrir.
    t.key(Key::Down).key(Key::Down).key(Key::Enter);
    assert_eq!(t.value("d"), "manzana");
}

#[test]
fn the_tab_key_takes_the_row_and_moves_on() {
    let mut t = typed("pe");
    t.key(Key::Down).key(Key::Tab);
    assert_eq!(t.value("d"), "pera");
    assert_eq!(t.js("document.activeElement.id"), "p");
}

#[test]
fn the_mouse_over_the_list_is_not_of_the_page() {
    let mut t = typed("man");
    t.move_to(SECOND.0, SECOND.1);
    assert_eq!(t.js("log.length + ' ' + under.matches(':hover')"), "0 false");
    t.click(SECOND.0, SECOND.1);
    assert_eq!(heard(&mut t), "input:d/insertReplacementText change:d");
    assert_eq!(t.value("d"), "mango");
    // Cerrada, lo de debajo vuelve a ser de la pagina.
    t.click(SECOND.0, SECOND.1);
    assert!(heard(&mut t).contains("click:under"), "no llego el clic");
}

#[test]
fn a_click_outside_closes_it_and_reaches_the_page() {
    let mut t = typed("man");
    t.click(280, 120);
    assert!(heard(&mut t).contains("mousedown:under"), "no llego el clic");
    t.click(FIRST.0, FIRST.1);
    assert!(heard(&mut t).contains("click:under"), "seguia abierta");
    assert_eq!(t.value("d"), "man");
}

#[test]
fn it_opens_on_a_click_and_on_show_picker_and_closes_when_nothing_matches() {
    let mut t = page(FIELD);
    t.click_on("d");
    t.click(FIRST.0, FIRST.1);
    assert_eq!(t.value("d"), "manzana");
    // Sin ninguna que valga no hay lista: el clic es de lo de debajo.
    t.js("d.value = ''; 0");
    t.click_on("d");
    t.text("zzz");
    heard(&mut t);
    t.click(FIRST.0, FIRST.1);
    assert!(heard(&mut t).contains("click:under"));
    // `showPicker()` desde una pulsacion.
    t.js("d.value = ''; p.addEventListener('click', () => { d.focus(); d.showPicker() }); 0");
    t.click_on("p");
    heard(&mut t);
    t.click(FIRST.0, FIRST.1);
    assert_eq!(t.value("d"), "manzana");
}

#[test]
fn the_browser_autofill_never_shows_with_them() {
    let mut t = Test::scripted();
    t.load(
        "<form><input id=u name=username autocomplete=username list=l><input id=q name=password type=password></form>\
         <datalist id=l><option value=ana></datalist>",
    );
    t.click_on("u");
    t.settle();
    assert!(t.host.autofill.iter().all(Option::is_none), "{:?}", t.host.autofill.len());
    // Sin nada que ofrecer, el autorrelleno vuelve.
    t.js("document.getElementById('l').textContent = ''; document.getElementById('q').focus(); document.getElementById('u').focus(); 0");
    t.settle();
    t.key(Key::Other);
    assert!(t.host.autofill.last().is_some_and(Option::is_some), "sin sugerencias no se anuncio el campo");
}

#[test]
fn a_range_snaps_to_the_marks_of_its_list() {
    let mut t = page(
        "<style>body{margin:0} #r{position:absolute;left:0;top:0;width:216px;height:16px;margin:0}</style>\
         <input type=range id=r list=m><datalist id=m><option value=25><option value=75></datalist>",
    );
    // 200 px de recorrido desde x = 8: la marca del 25 cae en 58.
    t.click(61, 8);
    assert_eq!(t.value("r"), "25");
    t.click(70, 8);
    assert_eq!(t.value("r"), "31");
}
