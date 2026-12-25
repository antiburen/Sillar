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
