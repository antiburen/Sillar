//! La composicion con un IME (UI Events, Input Events 2): el orden de sus avisos, como en Chrome.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;

/// Cada aviso: su nombre, su texto, si es de una composicion (`*`) y si se puede impedir (`+`).
const PAGE: &str =
    "<!DOCTYPE html><meta charset=utf-8><input id=i value=ab maxlength=4><button id=o>o</button><div id=e contenteditable>ab</div><script>var L = [];
for (const k of 'keydown keyup compositionstart compositionupdate compositionend beforeinput textInput input change blur'.split(' '))
  addEventListener(k, e => L.push(k + (k[0] === 'k' ? '/' + e.key : k === 'change' || k === 'blur' ? '' : ':' + e.data)
    + (e.isComposing ? '*' : '') + (e.cancelable && k[0] !== 'k' ? '+' : '')), true);</script>";

fn page(setup: &str) -> Test {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.js(&format!("{setup}; L.length = 0; 0"));
    t
}

fn log(t: &mut Test) -> String {
    t.js("L.splice(0).join(' ')")
}

fn preedit(t: &mut Test, text: &str) {
    t.input(InputEvent::ImePreedit { text: text.into(), cursor: None });
}

/// Como lo manda Windows: el texto definitivo y el final de la composicion.
fn commit(t: &mut Test, text: &str) {
    t.input(InputEvent::ImeCommit(text.into()));
    t.input(InputEvent::ImeEnd);
}

#[test]
fn en_un_campo() {
    let mut t = page("i.focus(); i.setSelectionRange(2, 2)");
    t.input(InputEvent::KeyDown { key: Key::Other, vk: 229, mods: Modifiers::default() });
    preedit(&mut t, "n");
    assert_eq!(log(&mut t), "keydown/Process compositionstart:+ compositionupdate:n beforeinput:n* input:n*");
    assert_eq!(t.js("i.value"), "abn");
    t.input(InputEvent::KeyUp { key: Key::Other, vk: 78, mods: Modifiers::default() });
    assert_eq!(log(&mut t), "keyup/n*");
    // El definitivo no pasa de `maxlength`.
    commit(&mut t, "cde");
    assert_eq!(log(&mut t), "compositionupdate:cde beforeinput:cde* textInput:cd+ input:cd* compositionend:cde");
    assert_eq!(t.js("i.value"), "abcd");
}

#[test]
fn cancelada_en_un_campo_y_sobre_lo_elegido() {
    let mut t = page("i.focus(); i.select()");
    preedit(&mut t, "n");
    assert!(log(&mut t).starts_with("compositionstart:ab+ "));
    preedit(&mut t, "");
    t.input(InputEvent::ImeEnd);
    assert_eq!(log(&mut t), "compositionupdate: beforeinput:* input:* compositionend:");
    assert_eq!(t.js("i.value"), "");
    // Un texto definitivo sin composicion es teclear.
    commit(&mut t, "x");
    assert_eq!(log(&mut t), "beforeinput:x+ textInput:x+ input:x");
}

#[test]
fn acaba_al_perder_el_foco_y_deja_lo_escrito() {
    let mut t = page("i.focus(); i.setSelectionRange(2, 2)");
    preedit(&mut t, "n");
    log(&mut t);
    t.click_on("o");
    assert_eq!(log(&mut t), "compositionend:n change blur");
    assert_eq!(t.js("i.value"), "abn");
    let mut t = page("e.focus(); getSelection().collapse(e.firstChild, 2)");
    preedit(&mut t, "n");
    log(&mut t);
    t.click_on("o");
    assert_eq!((log(&mut t), t.js("e.textContent")), ("compositionend:n blur".into(), "abn".into()));
}

#[test]
fn en_un_editable() {
    let mut t = page("e.focus(); getSelection().collapse(e.firstChild, 2)");
    preedit(&mut t, "n");
    assert_eq!(log(&mut t), "compositionstart:+ compositionupdate:n beforeinput:n* input:n*");
    commit(&mut t, "c");
    assert_eq!(log(&mut t), "compositionupdate:c beforeinput:c* textInput:c+ input:c* compositionend:c");
    preedit(&mut t, "d");
    preedit(&mut t, "");
    log(&mut t);
    t.input(InputEvent::ImeEnd);
    assert_eq!((log(&mut t), t.js("e.textContent")), ("compositionend:".into(), "abc".into()));
}
