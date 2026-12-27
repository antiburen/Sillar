//! `change` de los campos de texto: al perder el foco y con Intro, solo si el usuario cambio el
//! valor desde el ultimo. Lo mismo que hace Chrome.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::autofill::Role;
use sillar_engine::host::*;

const CTRL: Modifiers = Modifiers { ctrl: true, shift: false, alt: false, meta: false };

/// Un suceso por palabra: el tipo, el `id` de quien lo recibe y, en `change`, su valor.
const HEAR: &str = "window.log = []; window.hear = root => { for (const k of ['change', 'blur', 'click', 'submit']) \
    root.addEventListener(k, e => { const t = e.composedPath()[0]; if (t.id) log.push(k + ':' + t.id + (k === 'change' ? '=' + t.value : '')); }, true); }; hear(window)";

fn page(body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html>{body}<script>{HEAR}</script>"));
    t
}

/// Lo oido desde la ultima vez.
fn heard(t: &mut Test) -> String {
    t.settle();
    t.js("log.splice(0).join(' ')")
}

/// Enfoca `id` y deja el cursor al final, sin contar lo oido al hacerlo.
fn at_end(t: &mut Test, id: &str) {
    t.js(&format!("document.getElementById('{id}').focus(); 0"));
    t.key(Key::End);
    heard(t);
}

const FORM: &str = "<form id=f onsubmit='return false'><input id=d value=ab><button id=b>Ir</button></form><input id=x>";

#[test]
fn leaving_an_edited_field_fires_change_before_blur() {
    let mut t = page(FORM);
    at_end(&mut t, "d");
    t.text("z").key(Key::Tab);
    assert_eq!(heard(&mut t), "change:d=abz blur:d");
    // Sin editar, o devolviendolo a lo que habia, nada.
    at_end(&mut t, "d");
    t.key(Key::Tab);
    assert_eq!(heard(&mut t), "blur:d");
    at_end(&mut t, "d");
    t.text("q").key(Key::Backspace).key(Key::Tab);
    assert_eq!(heard(&mut t), "blur:d");
    // Por un script que se lleva o suelta el foco, igual.
    for leave in ["x.focus()", "d.blur()"] {
        at_end(&mut t, "d");
        t.text("y");
        t.js(&format!("{leave}; 0"));
        assert!(heard(&mut t).starts_with("change:d="), "{leave}");
    }
    // Es un evento de confianza que burbujea, no se cancela ni sale de una sombra.
    t.js("d.onchange = e => window.seen = [e.bubbles, e.cancelable, e.composed, e.isTrusted].join(); 0");
    at_end(&mut t, "d");
    t.text("w").key(Key::Tab);
    heard(&mut t);
    assert_eq!(t.js("seen"), "true,false,false,true");
}

#[test]
fn what_scripts_do_to_the_value_is_not_an_edit() {
    let mut t = page(FORM);
    let cases = [
        // (antes de teclear, teclas, despues de teclear, lo oido al salir)
        ("", "", "d.value = 's'", "blur:d"),
        ("", "", "d.setRangeText('Q')", "blur:d"),
        ("", "z", "d.value = 's'", "change:d=s blur:d"),
        ("", "z", "d.value = 'ab'", "blur:d"),
        ("d.value = 's'", "z", "", "change:d=sz blur:d"),
        ("d.oninput = () => d.value = 'ab'", "z", "", "blur:d"),
        ("d.oninput = () => d.value = d.value.toUpperCase()", "z", "", "change:d=ABZ blur:d"),
        ("d.onbeforeinput = e => e.preventDefault()", "z", "", "blur:d"),
        ("", "z", "d.readOnly = true", "change:d=abz blur:d"),
    ];
    for (before, typed, after, expected) in cases {
        t.js("d.oninput = d.onbeforeinput = null; d.readOnly = false; d.value = 'ab'; 0");
        t.js(&format!("d.focus(); {before}; 0"));
        t.key(Key::End);
        heard(&mut t);
        if !typed.is_empty() {
            t.text(typed);
        }
        t.js(&format!("{after}; 0"));
        t.key(Key::Tab);
        assert_eq!(heard(&mut t), expected, "{before} | {typed} | {after}");
    }
}

#[test]
fn enter_commits_before_the_implicit_submission() {
    let mut t = page(FORM);
    // Sin los `click` del boton por omision: aqui solo importa el orden de `change` y `submit`.
    let without_click = |heard: String| heard.split(' ').filter(|w| *w != "click:b").collect::<Vec<_>>().join(" ");
    at_end(&mut t, "d");
    t.text("z").key(Key::Enter);
    assert_eq!(without_click(heard(&mut t)), "change:d=abz submit:f");
    // Ya confirmado: ni otro Intro ni al salir.
    t.key(Key::Enter).key(Key::Tab);
    assert_eq!(without_click(heard(&mut t)), "submit:f blur:d");
    // Sin formulario tambien.
    at_end(&mut t, "x");
    t.text("z").key(Key::Enter);
    assert_eq!(heard(&mut t), "change:x=z");
    // Si la pagina cancela la tecla, no.
    t.js("x.addEventListener('keydown', e => e.key === 'Enter' && e.preventDefault()); 0");
    at_end(&mut t, "x");
    t.text("w").key(Key::Enter);
    assert_eq!(heard(&mut t), "");
    let mut t = page("<textarea id=a></textarea><input id=p type=password><input id=e type=email><input id=n type=number>");
    at_end(&mut t, "a");
    t.text("u").key(Key::Enter).text("v");
    assert_eq!(heard(&mut t), "");
    t.key(Key::Tab);
    assert_eq!(heard(&mut t), "change:a=u\nv blur:a");
    for (id, text) in [("p", "s"), ("e", "a@b"), ("n", "7")] {
        at_end(&mut t, id);
        t.text(text).key(Key::Enter);
        assert_eq!(heard(&mut t), format!("change:{id}={text}"));
    }
}

#[test]
fn a_click_elsewhere_commits_before_the_click() {
    let mut t = page(FORM);
    at_end(&mut t, "d");
    t.text("z").click_on("b");
    assert_eq!(heard(&mut t), "change:d=abz blur:d click:b submit:f");
    at_end(&mut t, "d");
    t.text("z").click(700, 500);
    assert_eq!(heard(&mut t), "change:d=abzz blur:d");
}

#[test]
fn every_way_of_editing_counts() {
    let mut t = page("<input id=d value=ab><input id=a><div id=c contenteditable>q</div><input id=s type=search value=k><input id=x>");
    let pasted = Clipboard { text: Some("pega".into()), ..Clipboard::default() };
    let mut id = 0;
    let mut command = |t: &mut Test, c: EditCommand, data: Option<&Clipboard>| {
        id += 1;
        t.page.edit(&mut t.host, c, id, data);
    };
    at_end(&mut t, "d");
    command(&mut t, EditCommand::Paste, Some(&pasted));
    t.key(Key::Tab);
    assert_eq!(heard(&mut t), "change:d=abpega blur:d");
    at_end(&mut t, "d");
    command(&mut t, EditCommand::SelectAll, None);
    command(&mut t, EditCommand::Cut, None);
    t.key(Key::Tab);
    assert_eq!(heard(&mut t), "change:d= blur:d");
    at_end(&mut t, "a");
    t.text("z");
    command(&mut t, EditCommand::Undo, None);
    t.key(Key::Tab);
    assert_eq!(heard(&mut t), "blur:a", "deshecho");
    at_end(&mut t, "d");
    t.key_with(Key::Backspace, CTRL).text("n").key(Key::Tab);
    assert_eq!(heard(&mut t), "change:d=n blur:d");
    // Una composicion confirmada.
    at_end(&mut t, "a");
    t.input(InputEvent::ImePreedit { text: "ni".into(), cursor: None });
    t.input(InputEvent::ImeCommit("日".into()));
    t.input(InputEvent::ImeEnd);
    t.key(Key::Tab);
    assert_eq!(heard(&mut t), "change:a=日 blur:a");
    // Un `contenteditable` no tiene `change`.
    t.js("c.focus(); 0");
    heard(&mut t);
    t.text("z").key(Key::Tab);
    assert_eq!(heard(&mut t), "blur:c");
}

#[test]
fn the_window_losing_focus_does_not_commit() {
    let mut t = page(FORM);
    at_end(&mut t, "d");
    t.text("z");
    t.input(InputEvent::Focus(false));
    assert_eq!(heard(&mut t), "blur:d");
    t.input(InputEvent::Focus(true));
    t.key(Key::Tab);
    assert_eq!(heard(&mut t), "change:d=abz blur:d");
}

#[test]
fn a_field_in_a_shadow_tree_commits_inside_it() {
    let mut t = page("<div id=h></div><input id=x>");
    t.js("const r = h.attachShadow({ mode: 'open' }); r.innerHTML = '<input id=s>'; hear(r); r.firstChild.focus(); 0");
    heard(&mut t);
    t.text("z").key(Key::Tab);
    // El `change` no sale de la sombra: solo lo oye quien escucha dentro.
    let heard = heard(&mut t);
    assert!(heard.starts_with("change:s=z blur:s"), "{heard}");
}

#[test]
fn a_filled_field_gets_one_change() {
    let mut t = page("<form action=/r method=post><input id=u autocomplete=username><input id=p type=password></form><input id=x>");
    t.click_on("u");
    t.text("an");
    heard(&mut t);
    let f = t.host.autofill.last().cloned().flatten().unwrap();
    t.page.autofill(&mut t.host, f.id, &[(Role::Username, "ana".into()), (Role::CurrentPassword, "s".into())]);
    assert_eq!(heard(&mut t), "change:u=ana change:p=s");
    t.key(Key::Tab).key(Key::Tab);
    assert!(!heard(&mut t).contains("change"));
}
