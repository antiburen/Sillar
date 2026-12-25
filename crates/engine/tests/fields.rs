//! Fallos de los campos frente a Chrome: cada prueba hace con el raton y el teclado lo que hace
//! una persona y mira lo que la pagina ve y lo que se enviaria.
#![forbid(unsafe_code)]

mod common;
use common::*;
use rsm_engine::host::*;

/// Lo oido desde la ultima vez.
fn heard(t: &mut Test) -> String {
    t.settle();
    t.js("log.splice(0).join(' ')")
}

/// Anota `tipo:id` de los sucesos de `kinds`, con la clase de los `input` que no sean `Event`.
fn page(body: &str, kinds: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html>{body}<script>window.log = []; for (const k of '{kinds}'.split(' ')) addEventListener(k, e => \
         log.push(k + ':' + e.target.id + (k === 'input' && e.constructor !== Event ? '/' + e.constructor.name : '') + \
         (k === 'click' ? '/' + e.detail : '')), true)</script>"
    ));
    t
}

const RADIOS: &str = "<form id=f><input type=radio name=r id=a value=a><input type=radio name=r id=b value=b>\
    <input type=radio name=r id=c value=c><input type=radio name=r id=d value=d disabled></form>";

#[test]
fn arrows_in_a_radio_group_check_what_the_form_sends() {
    let mut t = page(RADIOS, "click input change");
    t.click_on("a");
    heard(&mut t);
    let state = "[a.checked, b.checked, c.checked].map(Number).join('') + ' ' + new FormData(f).get('r')";
    for (key, id, expected) in [(Key::Right, "b", "010 b"), (Key::Down, "c", "001 c"), (Key::Left, "b", "010 b")] {
        t.key(key);
        assert_eq!(heard(&mut t), format!("click:{id}/0 input:{id} change:{id}"));
        assert_eq!(t.js(state), expected);
        assert_eq!(t.js("document.activeElement.id"), id);
    }
    // Si la pagina cancela el `click`, sigue marcado el de antes.
    t.js("c.addEventListener('click', e => e.preventDefault()); 0");
    t.key(Key::Right);
    assert_eq!(heard(&mut t), "click:c/0");
    assert_eq!(t.js(state), "010 b");
}

#[test]
fn a_radio_the_page_takes_away_on_focus_is_not_checked() {
    let mut t = page(RADIOS, "click input change");
    t.click_on("a");
    t.js("b.addEventListener('focus', () => b.disabled = true); c.addEventListener('focus', () => c.remove()); 0");
    heard(&mut t);
    // El desactivado al recibir el foco, y despues el quitado.
    for _ in 0..2 {
        t.key(Key::Right);
        assert_eq!(heard(&mut t), "");
        assert_eq!(t.js("a.checked + ' ' + b.checked + ' ' + new FormData(f).get('r')"), "true false a");
        t.click_on("a");
        heard(&mut t);
    }
    assert_eq!(t.js("document.getElementById('c')"), "null");
}

#[test]
fn a_radio_that_was_already_checked_does_not_change() {
    let mut t = page(&format!("{RADIOS}<label id=l for=a>a</label>"), "click input change");
    t.click_on("a");
    assert_eq!(heard(&mut t), "click:a/1 input:a change:a");
    t.click_on("a");
    assert_eq!(heard(&mut t), "click:a/1");
    t.click_on("l");
    let through_label = heard(&mut t);
    assert!(through_label.contains("click:a") && !through_label.contains("input") && !through_label.contains("change"), "{through_label}");
    t.key(Key::Space);
    assert_eq!(heard(&mut t), "click:a/0");
    // La casilla si cambia cada vez.
    t.js("document.body.insertAdjacentHTML('beforeend', '<input type=checkbox id=k>'); 0");
    for _ in 0..2 {
        t.click_on("k");
        assert_eq!(heard(&mut t), "click:k/1 input:k change:k");
    }
}

const REQUIRED: &str = "<style>input:user-invalid { box-sizing: border-box; width: 123px }</style><form id=f action=/r><input id=o required style='margin-bottom:900px'><input id=r required><input id=go type=submit>\
    </form><form id=g action=/r><input id=only required></form>";

#[test]
fn an_invalid_form_focuses_the_first_bad_field_and_says_why() {
    let mut t = page(REQUIRED, "invalid submit focus");
    // Con el boton, con Intro sin boton y desde un script.
    t.click_on("go");
    assert_eq!(heard(&mut t), "focus:go invalid:o invalid:r focus:o");
    // El aviso: el primero queda con el foco y con el estilo de tocado.
    assert_eq!(t.js("document.activeElement.id"), "o");
    assert_eq!(t.rect("o")[2], 123.0);
    assert!(t.host.navigations.is_empty(), "no se envia");
    t.click_on("only").key(Key::Enter);
    assert_eq!(heard(&mut t), "focus:only invalid:only");
    for call in ["f.requestSubmit()", "f.reportValidity()"] {
        t.js(&format!("only.focus(); log.length = 0; {call}; 0"));
        assert_eq!(heard(&mut t), "invalid:o invalid:r focus:o", "{call}");
    }
    // `checkValidity` no mueve nada.
    t.js("only.focus(); log.length = 0; f.checkValidity(); 0");
    assert_eq!(heard(&mut t), "invalid:o invalid:r");
    assert_eq!(t.js("document.activeElement.id"), "only");
    // Si la pagina cancela el `invalid` del primero, el foco va al siguiente.
    t.js("o.addEventListener('invalid', e => e.preventDefault()); f.requestSubmit(); 0");
    assert_eq!(heard(&mut t), "invalid:o invalid:r focus:r");
}

#[test]
fn choosing_or_sliding_fires_a_plain_input_event() {
    let mut t = page(
        "<div id=h></div><select id=s><option>a</option><option>b</option></select><input type=range id=g>\
         <input type=date id=d value=2026-03-15><input id=x><input type=checkbox id=k>",
        "input",
    );
    t.js("s.focus(); 0");
    t.key(Key::Down);
    assert_eq!(heard(&mut t), "input:s");
    t.js("g.focus(); 0");
    t.key(Key::Right);
    assert_eq!(heard(&mut t), "input:g");
    t.js("d.focus(); 0");
    t.key(Key::Up);
    assert_eq!(heard(&mut t), "input:d");
    t.click_on("k");
    assert_eq!(heard(&mut t), "input:k");
    // Escribir sigue siendo un `InputEvent`.
    t.click_on("x").text("q");
    assert_eq!(heard(&mut t), "input:x/InputEvent");
    // Y sale de una sombra, como el de escribir.
    t.js("const r = h.attachShadow({ mode: 'open' }); r.innerHTML = '<select id=in><option>a</option><option>b</option></select>'; r.firstChild.focus(); \
          window.out = []; h.addEventListener('input', e => out.push(e.constructor.name + ' ' + e.composed + ' ' + e.bubbles)); 0");
    t.key(Key::Down);
    t.settle();
    assert_eq!(t.js("out.join()"), "Event true true");
}
