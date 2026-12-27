//! El selector de `<input type=color>`: se hace con el raton y el teclado lo que hace una persona
//! y se mira lo que la pagina ve. Lo desplegado no es del documento: ni las teclas que usa ni el
//! raton sobre ello le llegan.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;

/// El campo ocupa de (10, 10) a (54, 30). El selector queda debajo, desde (10, 30): el cuadro de
/// (18, 38) a (238, 168), el tono de (18, 178) a (238, 190) y las muestras desde (18, 234).
const FIELD: &str = "<style>body{margin:0} #c,#p{position:absolute;left:10px;width:44px;height:20px;margin:0;padding:0;border:0} \
    #c{top:10px} #p{top:400px}</style><form id=f action=/s><input type=color id=c name=c value=#ff0000></form><input id=p>";
const TOP_LEFT: (i32, i32) = (18, 38);

/// Una pagina que anota lo que oye.
fn page(body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html>{body}<script>window.log = []; for (const k of 'keydown keyup input change mousedown mouseup mousemove click submit'.split(' ')) \
         addEventListener(k, e => {{ log.push(k + ':' + (e.target.id || e.target.localName) + (e.key ? '/' + e.key : '')); \
         if (k === 'submit') e.preventDefault() }}, true)</script>"
    ));
    t
}

fn heard(t: &mut Test) -> String {
    t.settle();
    t.js("log.splice(0).filter(l => !l.startsWith('mousemove')).join(' ')")
}

fn opened(body: &str) -> Test {
    let mut t = page(body);
    t.click_on("c");
    assert!(heard(&mut t).ends_with("click:c"));
    t
}

fn held(t: &mut Test, (x, y): (i32, i32)) {
    t.input(InputEvent::MouseMove { x, y, left: true, mods: Modifiers::default() });
}

fn press(t: &mut Test, (x, y): (i32, i32)) {
    t.move_to(x, y);
    t.input(InputEvent::MouseDown { button: MouseButton::Left, x, y, clicks: 1, mods: Modifiers::default() });
}

fn release(t: &mut Test, (x, y): (i32, i32)) {
    t.input(InputEvent::MouseUp { button: MouseButton::Left, x, y, mods: Modifiers::default() });
}

#[test]
fn input_while_dragging_and_change_on_closing() {
    let mut t = opened(FIELD);
    press(&mut t, TOP_LEFT);
    assert_eq!(heard(&mut t), "input:c");
    assert_eq!(t.value("c"), "#ffffff");
    // Arrastrando fuera del selector se sigue: abajo del todo, negro.
    held(&mut t, (0, 500));
    assert_eq!(heard(&mut t), "input:c");
    assert_eq!(t.value("c"), "#000000");
    release(&mut t, (0, 500));
    // Suelto, mover el raton ya no cambia nada.
    t.move_to(TOP_LEFT.0, TOP_LEFT.1);
    assert_eq!(heard(&mut t), "");
    // Pulsar entre las partes y arrastrar tampoco arrastra lo de antes.
    press(&mut t, (12, 32));
    held(&mut t, (100, 100));
    release(&mut t, (100, 100));
    assert_eq!(heard(&mut t), "");
    // Pulsar fuera lo cierra, con `change`, y el clic no es de la pagina.
    t.click(400, 405);
    assert_eq!(heard(&mut t), "change:c");
    t.click(400, 405);
    assert!(heard(&mut t).contains("click:"), "cerrado, el clic vuelve a ser de la pagina");
}

#[test]
fn escape_puts_back_the_value_it_had() {
    let mut t = opened(FIELD);
    press(&mut t, TOP_LEFT);
    release(&mut t, TOP_LEFT);
    heard(&mut t);
    t.key(Key::Escape);
    assert_eq!(heard(&mut t), "input:c");
    assert_eq!(t.value("c"), "#ff0000");
    assert_eq!(t.js("c.value"), "#ff0000");
}

#[test]
fn the_keyboard_opens_it_moves_it_and_commits() {
    let mut t = page(FIELD);
    t.key(Key::Tab);
    heard(&mut t);
    t.key(Key::Enter);
    assert!(heard(&mut t).contains("click:c"));
    // Ninguna de estas llega a la pagina.
    t.key(Key::PageDown);
    assert_eq!(heard(&mut t), "input:c");
    assert_eq!(t.value("c"), "#e60000");
    t.key(Key::Tab).key(Key::Right);
    assert_eq!(heard(&mut t), "input:c");
    assert_eq!(t.value("c"), "#e60400");
    t.key(Key::Enter);
    assert_eq!(heard(&mut t), "change:c");
    assert_eq!(t.js("document.activeElement.id"), "c");
}

#[test]
fn the_swatches_of_its_list_choose_and_close() {
    let body = FIELD.replace("value=#ff0000>", "value=#ff0000 list=l><datalist id=l><option value=green><option value=#0000ff></datalist>");
    let mut t = opened(&body);
    // La segunda muestra.
    t.click(18 + 22 + 9, 243);
    assert_eq!(heard(&mut t), "input:c change:c");
    assert_eq!(t.value("c"), "#0000ff");
    t.key(Key::Escape);
    assert_eq!(t.value("c"), "#0000ff");
}

#[test]
fn a_script_opens_it_only_with_a_user_gesture() {
    let body = format!("{FIELD}<button id=b style=position:absolute;left:100px;top:10px onclick=c.click()>b</button>");
    let mut t = page(&body);
    t.js("c.click(); try { c.showPicker() } catch (e) { window.why = e.name }");
    assert_eq!(t.js("why"), "NotAllowedError");
    heard(&mut t);
    press(&mut t, TOP_LEFT);
    release(&mut t, TOP_LEFT);
    assert_eq!(t.value("c"), "#ff0000", "sin gesto no se abrio");
    // El `click()` de un boton pulsado, si.
    t.click_on("b");
    heard(&mut t);
    press(&mut t, TOP_LEFT);
    assert_eq!(t.value("c"), "#ffffff");
}

#[test]
fn a_page_that_cancels_the_click_keeps_it_closed() {
    let body = format!("{FIELD}<script>c.addEventListener('click', e => e.preventDefault())</script>");
    let mut t = opened(&body);
    press(&mut t, TOP_LEFT);
    assert_eq!(t.value("c"), "#ff0000");
}

#[test]
fn what_a_script_writes_while_it_is_open_is_taken() {
    let mut t = opened(FIELD);
    t.js("c.value = '#0000ff'");
    t.settle();
    // Bajar el brillo del azul que puso el script.
    t.key(Key::PageDown);
    assert_eq!(t.value("c"), "#0000e6");
    // Cambiar de tipo lo cierra.
    t.js("c.type = 'text'");
    t.settle();
    heard(&mut t);
    t.key(Key::PageDown);
    assert!(heard(&mut t).contains("keydown:c/PageDown"));
}

#[test]
fn alpha_and_display_p3_reach_the_page_as_css_colors() {
    let body = FIELD.replace("type=color", "type=color alpha colorspace=display-p3").replace("value=#ff0000", "value=red");
    let mut t = opened(&body);
    assert_eq!(t.js("c.value"), "color(display-p3 0.917488 0.200287 0.138561)");
    press(&mut t, TOP_LEFT);
    release(&mut t, TOP_LEFT);
    assert_eq!(t.js("c.value"), "color(display-p3 1 1 1)");
    t.key(Key::Escape);
    // Quitar los atributos vuelve a escribir el valor como se escribe sin ellos.
    t.js("c.value = 'rgb(0 0 255 / 0.5)'");
    // El azul de sRGB, en Display P3.
    assert_eq!(t.js("c.value"), "color(display-p3 0 0 0.959588 / 0.5)");
    t.js("c.removeAttribute('alpha'); c.removeAttribute('colorspace')");
    assert_eq!(t.js("c.value"), "#0000ff");
    t.settle();
    assert_eq!(t.value("c"), "#0000ff");
}
