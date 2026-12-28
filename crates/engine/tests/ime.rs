//! Lo que el motor dice al anfitrion para el metodo de entrada (si lo que tiene el teclado es una
//! contrasena y el texto junto al cursor) y lo que borra cuando este lo pide.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::InputEvent;

/// Lo ultimo dicho: si se puede escribir y si es una contrasena.
fn told(t: &mut Test) -> (bool, bool) {
    t.tick(0).paint();
    (*t.host.text_input.last().unwrap(), *t.host.passwords.last().unwrap())
}

const PLAIN: (bool, bool) = (true, false);
const SECRET: (bool, bool) = (true, true);

fn focus(t: &mut Test, expr: &str) -> (bool, bool) {
    t.js(&format!("{expr}.focus(); 0"));
    told(t)
}

#[test]
fn a_password_is_told_as_such_also_when_the_type_changes_under_the_focus() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><input id=t><input id=p type=password><input id=r type=PassWord readonly><input id=c value=x><textarea id=a></textarea>");
    assert_eq!(focus(&mut t, "t"), PLAIN);
    assert_eq!(focus(&mut t, "p"), SECRET);
    assert_eq!(focus(&mut t, "a"), PLAIN);
    // De solo lectura no se escribe.
    assert_eq!(focus(&mut t, "r"), (false, false));
    assert_eq!(focus(&mut t, "c"), PLAIN);
    // El cursor no se mueve: solo cambia lo que es.
    t.js("c.type = 'password'; 0");
    assert_eq!(told(&mut t), SECRET);
    // Lo que ha sido contrasena lo sigue siendo, aunque se muestre.
    t.js("c.type = 'text'; 0");
    assert_eq!(told(&mut t), SECRET);
    assert_eq!(focus(&mut t, "t"), PLAIN);
}

#[test]
fn text_hidden_with_text_security_counts_as_a_password() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><input id=t><textarea id=a style='-webkit-text-security:square'></textarea>\
         <div id=m contenteditable style='-webkit-text-security:disc'>x</div><div id=e contenteditable>y<span id=s style='-webkit-text-security:circle'>z</span></div>",
    );
    assert_eq!(focus(&mut t, "t"), PLAIN);
    t.js("t.style.webkitTextSecurity = 'disc'; 0");
    assert_eq!(told(&mut t), SECRET);
    t.js("t.style.webkitTextSecurity = 'none'; 0");
    assert_eq!(told(&mut t), PLAIN);
    assert_eq!(focus(&mut t, "a"), SECRET);
    t.js("m.focus(); getSelection().collapse(m.firstChild, 1); 0");
    assert_eq!(told(&mut t), SECRET);
    // En lo editable manda donde esta el cursor.
    t.js("e.focus(); getSelection().collapse(e.firstChild, 1); 0");
    assert_eq!(told(&mut t), PLAIN);
    t.js("getSelection().collapse(s.firstChild, 1); 0");
    assert_eq!(told(&mut t), SECRET);
}

#[test]
fn a_password_in_a_shadow_tree_or_a_blank_frame_is_told_too() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><div id=h></div><iframe id=f style='width:300px;height:100px'></iframe><input id=t>");
    t.js("const root = h.attachShadow({mode: 'closed'}); root.innerHTML = '<input type=password><input>'; \
          var s = root.firstChild, u = root.lastChild; f.contentDocument.body.innerHTML = '<input id=i type=password><input id=j>'; 0");
    assert_eq!(focus(&mut t, "s"), SECRET);
    assert_eq!(focus(&mut t, "u"), PLAIN);
    t.settle();
    assert_eq!(focus(&mut t, "f.contentDocument.getElementById('i')"), SECRET);
    assert_eq!(focus(&mut t, "f.contentDocument.getElementById('j')"), PLAIN);
    assert_eq!(focus(&mut t, "t"), PLAIN);
}

/// El ultimo texto de alrededor dicho: texto, cursor y otro extremo, en bytes.
fn around(t: &mut Test) -> Option<(String, usize, usize)> {
    t.tick(0).paint();
    t.host.arounds.last().unwrap().clone()
}

/// En Windows el sistema no lo pide asi: no sale nunca del documento.
fn known(text: &str, cursor: usize, anchor: usize) -> Option<(String, usize, usize)> {
    (!cfg!(windows)).then(|| (text.into(), cursor, anchor))
}

fn delete(t: &mut Test, before: usize, after: usize) {
    t.js("log.length = 0; 0");
    t.input(InputEvent::ImeDelete { before, after });
}

/// Apunta los `beforeinput` e `input`, y deja cancelar los primeros.
const RECORD: &str = "<script>var log = [], stop = false; \
    for (const k of ['beforeinput', 'input']) addEventListener(k, e => { log.push(k + ':' + e.inputType + ':' + e.data + ':' + e.isComposing); \
    if (stop && k === 'beforeinput') e.preventDefault(); }, true);</script>";

const BACK: &str = "beforeinput:deleteContentBackward:null:false,input:deleteContentBackward:null:false";
const FORWARD: &str = "beforeinput:deleteContentForward:null:false,input:deleteContentForward:null:false";

#[test]
fn a_field_tells_what_surrounds_the_cursor_and_deletes_what_is_asked() {
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html><input id=t value='a\u{f1}oXYb\u{f1}z'><textarea id=a></textarea><input id=p type=password value=clave>{RECORD}"));
    t.js("t.focus(); t.setSelectionRange(3, 5); 0");
    assert_eq!(around(&mut t), known("a\u{f1}oXYb\u{f1}z", 6, 4));
    // Cada borrado, con sus sucesos, y lo elegido sigue elegido.
    delete(&mut t, 3, 1);
    assert_eq!(t.js("log.join()"), format!("{FORWARD},{BACK}"));
    assert_eq!(t.js("[t.value, t.selectionStart, t.selectionEnd].join()"), "aXY\u{f1}z,1,3");
    assert_eq!(around(&mut t), known("aXY\u{f1}z", 3, 1));
    // Cancelado no se borra, y quien lo pidio vuelve a saber lo que hay.
    t.js("stop = true; 0");
    let told = t.host.arounds.len();
    delete(&mut t, 1, 0);
    assert_eq!(t.js("log.join()"), "beforeinput:deleteContentBackward:null:false");
    assert_eq!(t.js("t.value"), "aXY\u{f1}z");
    assert_eq!(around(&mut t), known("aXY\u{f1}z", 3, 1));
    assert!(t.host.arounds.len() > told);
    // Partiendo un caracter o mas de lo que hay, nada.
    t.js("stop = false; 0");
    delete(&mut t, 2, 1);
    assert_eq!(t.js("t.value"), "aXY\u{f1}z");
    delete(&mut t, 0, 40);
    assert_eq!(t.js("t.value"), "aXY\u{f1}z");
    // El texto de una composicion no rodea a nada.
    t.js("a.value = 'uno '; a.focus(); 0");
    assert_eq!(around(&mut t), known("uno ", 4, 4));
    t.input(InputEvent::ImePreedit { text: "do".into(), cursor: Some(2) });
    assert_eq!(around(&mut t), known("uno ", 4, 4));
    // Borrar a media composicion no la acaba.
    t.input(InputEvent::ImePreedit { text: String::new(), cursor: None });
    delete(&mut t, 1, 0);
    assert_eq!(t.js("a.value"), "uno");
    t.input(InputEvent::ImeCommit(" dos".into()));
    assert_eq!(t.js("a.value"), "uno dos");
    // De un texto largo, lo que rodea al cursor.
    t.js("a.value = 'x'.repeat(9000); a.setSelectionRange(8000, 8000); 0");
    match around(&mut t) {
        Some((text, cursor, anchor)) => assert!(text.len() == 4000 && cursor == anchor && cursor > 1000, "{} {cursor}", text.len()),
        None => assert_eq!(known("", 0, 0), None),
    }
    // De una contrasena no se dice nada ni se borra nada, tampoco si ahora se muestra.
    for ty in ["password", "text"] {
        t.js(&format!("p.type = '{ty}'; p.focus(); p.setSelectionRange(5, 5); 0"));
        assert_eq!(around(&mut t), None);
        delete(&mut t, 1, 0);
        assert_eq!(t.js("[p.value, log.length].join()"), "clave,0");
    }
}

#[test]
fn an_editable_tells_of_its_text_node_and_deletes_inside_it() {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><div id=e contenteditable>a\u{f1}oXYb\u{f1}z<b>negrita</b></div><div id=m contenteditable style='-webkit-text-security:disc'>clave</div>{RECORD}"
    ));
    let select = |t: &mut Test, a: u32, f: u32| t.js(&format!("e.focus(); getSelection().setBaseAndExtent(e.firstChild, {a}, e.firstChild, {f}); 0"));
    let state = "[e.firstChild.data, getSelection().anchorOffset, getSelection().focusOffset].join()";
    select(&mut t, 3, 5);
    assert_eq!(around(&mut t), known("a\u{f1}oXYb\u{f1}z", 6, 4));
    delete(&mut t, 3, 1);
    assert_eq!(t.js("log.join()"), format!("{FORWARD},{BACK}"));
    assert_eq!(t.js(state), "aXY\u{f1}z,1,3");
    assert_eq!(around(&mut t), known("aXY\u{f1}z", 3, 1));
    // Sin seleccion, el cursor queda donde se borro.
    select(&mut t, 3, 3);
    delete(&mut t, 2, 0);
    assert_eq!(t.js(state), "a\u{f1}z,1,1");
    // Los dos bytes de la enie.
    delete(&mut t, 0, 2);
    assert_eq!(t.js(state), "az,1,1");
    // Cancelado, nada cambia.
    t.js("stop = true; 0");
    delete(&mut t, 1, 0);
    assert_eq!(t.js("log.join()"), "beforeinput:deleteContentBackward:null:false");
    assert_eq!(t.js(state), "az,1,1");
    t.js("stop = false; 0");
    // Lo que no esta en el nodo no se dio ni se borra.
    delete(&mut t, 2, 0);
    assert_eq!(t.js("[e.textContent, log.length].join()"), "aznegrita,0");
    // Con la seleccion en dos nodos no hay texto de alrededor.
    t.js("getSelection().setBaseAndExtent(e.firstChild, 0, e.lastChild.firstChild, 2); 0");
    assert_eq!(around(&mut t), None);
    // Ni de un texto tapado.
    t.js("m.focus(); getSelection().collapse(m.firstChild, 5); 0");
    assert_eq!(around(&mut t), None);
    delete(&mut t, 1, 0);
    assert_eq!(t.js("[m.textContent, log.length].join()"), "clave,0");
}

#[test]
fn a_field_in_a_blank_frame_is_told_of_and_deleted_from_too() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><iframe id=f style='width:300px;height:100px'></iframe>");
    t.js("f.contentDocument.body.innerHTML = '<input id=i value=hola>'; 0");
    t.settle();
    t.js("f.contentDocument.getElementById('i').focus(); 0");
    assert_eq!(around(&mut t), known("hola", 4, 4));
    t.input(InputEvent::ImeDelete { before: 2, after: 0 });
    assert_eq!(t.js("f.contentDocument.getElementById('i').value"), "ho");
    t.settle();
    assert_eq!(around(&mut t), known("ho", 2, 2));
}

#[test]
fn deleting_in_the_middle_of_a_composition_does_not_start_another() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><div id=e contenteditable>uno</div><script>var log = []; \
         for (const k of ['compositionstart', 'compositionend']) addEventListener(k, e => log.push(k + ':' + e.data), true);</script>",
    );
    t.js("e.focus(); getSelection().collapse(e.firstChild, 3); 0");
    assert_eq!(around(&mut t), known("uno", 3, 3));
    t.input(InputEvent::ImePreedit { text: "do".into(), cursor: Some(2) });
    // Mientras se compone, el documento lleva el texto provisional: vale lo de antes.
    assert_eq!(around(&mut t), known("uno", 3, 3));
    t.input(InputEvent::ImePreedit { text: String::new(), cursor: None });
    t.input(InputEvent::ImeDelete { before: 1, after: 0 });
    t.input(InputEvent::ImeCommit(" dos".into()));
    assert_eq!(t.js("e.textContent"), "un dos");
    assert_eq!(t.js("log.join()"), "compositionstart:,compositionend: dos");
}

#[test]
fn the_purpose_of_a_field_comes_from_inputmode_and_then_from_its_type() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><input id=t><input id=m type=EMail><input id=p type=tel><input id=u type=url><input id=n type=number>\
         <input id=s type=search><input id=d inputmode=Decimal><input id=i type=email inputmode=numeric><input id=k type=url inputmode=text>\
         <input id=x type=tel inputmode=nada><textarea id=a inputmode=email></textarea><textarea id=b type=email></textarea>\
         <div id=e contenteditable inputmode=url>y<b id=in>z</b></div><div id=h></div>",
    );
    // Los numeros de `content_purpose`: normal 0, cifras 2, numero 3, telefono 4, url 5, correo 6.
    let cases = [("t", 0), ("m", 6), ("p", 4), ("u", 5), ("n", 3), ("s", 0), ("d", 3), ("i", 2), ("k", 0), ("x", 4), ("a", 6), ("b", 0)];
    for (id, purpose) in cases {
        assert_eq!(focus(&mut t, id), PLAIN, "{id}");
        assert_eq!(t.host.purposes.last(), Some(&purpose), "{id}");
    }
    // En lo editable manda el anfitrion de la edicion, no el nodo del cursor.
    t.js("e.focus(); getSelection().collapse(document.getElementById('in').firstChild, 1); 0");
    assert_eq!(told(&mut t), PLAIN);
    assert_eq!(t.host.purposes.last(), Some(&5));
    // Cambiarlo con el campo enfocado se vuelve a decir.
    assert_eq!(focus(&mut t, "t"), PLAIN);
    t.js("t.setAttribute('inputmode', 'tel'); 0");
    assert_eq!(told(&mut t), PLAIN);
    assert_eq!(t.host.purposes.last(), Some(&4));
}
