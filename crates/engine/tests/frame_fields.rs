//! Los campos de formulario de los documentos en blanco de los marcos, con teclas y raton de
//! verdad: se usan como los de la pagina, con los sucesos y el foco en su documento.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;
use sillar_gfx::Color;

/// Una pagina con un marco en blanco de 400x300 en la esquina y un campo suyo debajo. `body` es
/// lo de dentro del marco; `L` apunta los sucesos de su documento y `P` los de la pagina.
fn page(body: &str) -> Test {
    page_in(Test::scripted(), body)
}

fn page_in(mut t: Test, body: &str) -> Test {
    let mut h = head("https://example.test/dir/page.html", "text/html; charset=utf-8");
    h.headers = t.headers.clone();
    t.page.load_document(&mut t.host, &h, t.script.clone());
    t.page.document_data(
        &mut t.host,
        b"<!DOCTYPE html><body style='margin:0'><iframe id=f style='border:0;display:block;width:400px;height:300px'></iframe><input id=out><script></script>",
    );
    t.page.document_end(&mut t.host, false);
    for _ in 0..3 {
        t.serve();
        t.tick(0);
    }
    for k in t.host.frame_loads.iter().map(|f| f.0).collect::<Vec<_>>() {
        t.page.frame_loaded(&mut t.host, k);
    }
    t.settle();
    t.js(&format!(
        "var d = f.contentDocument, w = f.contentWindow, L = [], P = []; d.body.style.margin = '0'; d.body.innerHTML = {body:?}; \
         var $ = id => d.getElementById(id); \
         for (const k of ['focus','blur','keydown','keypress','beforeinput','input','change','click','submit','compositionstart','compositionend']) {{ \
            d.addEventListener(k, e => L.push(k + (e.inputType ? '(' + e.inputType + ')' : '') + ' ' + (e.target.id || e.target.localName)), true); \
            document.addEventListener(k, e => P.push(k + ' ' + (e.target.id || e.target.localName)), true); }} 0"
    ));
    t.paint();
    t
}

/// La caja del elemento `id` del marco, que esta en la esquina de la pagina.
fn rect(t: &mut Test, id: &str) -> [f32; 4] {
    let v = t.js(&format!("{{ const r = $('{id}').getBoundingClientRect(); [r.x, r.y, r.width, r.height].join() }}"));
    let v: Vec<f32> = v.split(',').map(|s| s.parse().unwrap()).collect();
    [v[0], v[1], v[2], v[3]]
}

fn click(t: &mut Test, id: &str) {
    let r = rect(t, id);
    t.click((r[0] + r[2] / 2.0) as i32, (r[1] + r[3] / 2.0) as i32);
}

/// Los sucesos del marco desde la ultima vez; `only`: solo los de esas clases.
fn heard(t: &mut Test, only: &str) -> String {
    t.js(&format!("L.splice(0).filter(e => !'{only}' || '{only}'.split(' ').some(k => e.startsWith(k + ' ') || e.startsWith(k + '('))).join('; ')"))
}

fn value(t: &mut Test, id: &str) -> String {
    t.js(&format!("$('{id}').value"))
}

/// Quien tiene el foco en cada documento.
fn active(t: &mut Test) -> String {
    t.js("(d.activeElement.id || d.activeElement.localName) + ' ' + (document.activeElement.id || document.activeElement.localName)")
}

fn ctrl(t: &mut Test, command: EditCommand) {
    t.page.edit(&mut t.host, command, 1, None);
    t.settle();
}

const SHIFT: Modifiers = Modifiers { shift: true, ctrl: false, alt: false, meta: false };

#[test]
fn a_text_field_in_a_blank_frame_takes_the_keyboard() {
    let mut t = page("<input id=i style='width:200px'>");
    click(&mut t, "i");
    assert_eq!(active(&mut t), "i f");
    assert_eq!(heard(&mut t, "focus click"), "focus i; click i");
    t.text("a").text("b");
    assert_eq!(value(&mut t, "i"), "ab");
    assert_eq!(t.js("$('i').selectionStart"), "2");
    assert_eq!(heard(&mut t, ""), "keypress i; beforeinput(insertText) i; input(insertText) i; keypress i; beforeinput(insertText) i; input(insertText) i");
    t.key(Key::Backspace);
    assert_eq!(value(&mut t, "i"), "a");
    assert_eq!(heard(&mut t, "beforeinput input"), "beforeinput(deleteContentBackward) i; input(deleteContentBackward) i");
    t.key(Key::Home).text("z");
    assert_eq!(value(&mut t, "i"), "za");
    // Mayus+Fin selecciona y lo tecleado lo sustituye.
    t.key_with(Key::End, SHIFT);
    assert_eq!(t.js("$('i').selectionStart + ' ' + $('i').selectionEnd"), "1 2");
    t.text("y");
    assert_eq!(value(&mut t, "i"), "zy");
    // La pagina no oye nada de esto.
    assert_eq!(t.js("P.join()"), "");
    // Al salir, `change` y `blur` en su documento.
    heard(&mut t, "");
    t.click_on("out");
    assert_eq!(heard(&mut t, "change blur"), "change i; blur i");
    assert_eq!(active(&mut t), "body out");
    // Y lo que se teclee ya no va al marco.
    t.text("q");
    assert_eq!((value(&mut t, "i"), t.value("out")), ("zy".to_string(), "q".to_string()));
}

#[test]
fn the_mouse_selects_in_a_frame_field() {
    let mut t = page("<input id=i style='width:200px;font:16px monospace' value='uno dos'>");
    let r = rect(&mut t, "i");
    let y = (r[1] + r[3] / 2.0) as i32;
    let none = Modifiers::default();
    t.input(InputEvent::MouseDown { button: MouseButton::Left, x: 8, y, clicks: 2, mods: none });
    t.input(InputEvent::MouseUp { button: MouseButton::Left, x: 8, y, mods: none });
    assert_eq!(t.js("$('i').selectionStart + ' ' + $('i').selectionEnd"), "0 3");
    // Arrastrando, tambien fuera del marco.
    t.input(InputEvent::MouseDown { button: MouseButton::Left, x: 150, y, clicks: 1, mods: none });
    t.input(InputEvent::MouseMove { x: -20, y, left: true, mods: none });
    t.input(InputEvent::MouseUp { button: MouseButton::Left, x: -20, y, mods: none });
    assert_eq!(t.js("$('i').selectionStart + ' ' + $('i').selectionEnd"), "0 7");
}

#[test]
fn a_textarea_in_a_blank_frame_breaks_lines() {
    let mut t = page("<textarea id=a rows=4></textarea>");
    click(&mut t, "a");
    heard(&mut t, "");
    t.text("u").key(Key::Enter).text("d");
    assert_eq!(t.js("JSON.stringify($('a').value)"), "\"u\\nd\"");
    assert!(heard(&mut t, "beforeinput").contains("beforeinput(insertLineBreak) a"));
    t.key(Key::Up).text("x");
    assert_eq!(t.js("JSON.stringify($('a').value)"), "\"ux\\nd\"");
}

#[test]
fn clipboard_history_and_menu_reach_frame_fields() {
    let mut t = page("<input id=i value=abc>");
    click(&mut t, "i");
    ctrl(&mut t, EditCommand::SelectAll);
    ctrl(&mut t, EditCommand::Copy);
    assert_eq!(t.host.clipboard_writes.last().and_then(|w| w.2.text.clone()).as_deref(), Some("abc"));
    ctrl(&mut t, EditCommand::Cut);
    assert_eq!(value(&mut t, "i"), "");
    let data = Clipboard { text: Some("xy".into()), html: None, image: None };
    t.page.edit(&mut t.host, EditCommand::Paste, 2, Some(&data));
    t.settle();
    assert_eq!(value(&mut t, "i"), "xy");
    ctrl(&mut t, EditCommand::Undo);
    assert_eq!(value(&mut t, "i"), "");
    ctrl(&mut t, EditCommand::Redo);
    assert_eq!(value(&mut t, "i"), "xy");
    let r = rect(&mut t, "i");
    t.click_with((r[0] + 5.0) as i32, (r[1] + 5.0) as i32, MouseButton::Right, Modifiers::default());
    let menu = t.host.menus.last().expect("menu");
    assert_eq!((menu.editable, menu.flags.paste, menu.flags.undo), (true, true, true));
}

/// El cursor de un campo de un marco se ve sobre el hueco, parpadea, y el metodo de entrada sabe
/// donde esta.
#[test]
fn the_caret_of_a_frame_field_is_painted_and_blinks() {
    let mut t = page("<input id=i style='width:200px;border:0;font-size:20px;caret-color:red;color:transparent'>");
    let red = |t: &mut Test| !fills(&t.paint(), Color::rgb(255, 0, 0)).is_empty();
    assert!(!red(&mut t));
    click(&mut t, "i");
    assert!(red(&mut t));
    t.tick(540);
    assert!(!red(&mut t));
    t.tick(540);
    assert!(red(&mut t));
    assert_eq!(t.host.text_input.last(), Some(&true));
    let before = t.host.carets.last().copied().unwrap();
    t.text("m").tick(0).paint();
    let after = t.host.carets.last().copied().unwrap();
    assert!(after.x > before.x, "{before:?} {after:?}");
    // Con algo seleccionado no hay cursor, y el metodo de entrada sigue.
    ctrl(&mut t, EditCommand::SelectAll);
    assert!(!red(&mut t));
    assert_eq!(t.host.text_input.last(), Some(&true));
    t.click_on("out");
    assert!(!red(&mut t));
}

#[test]
fn ime_composes_in_a_frame_field() {
    let mut t = page("<input id=i>");
    click(&mut t, "i");
    heard(&mut t, "");
    t.input(InputEvent::ImePreedit { text: "k".into(), cursor: None });
    assert_eq!(value(&mut t, "i"), "k");
    t.input(InputEvent::ImeCommit("\u{304b}".into()));
    t.input(InputEvent::ImeEnd);
    assert_eq!(value(&mut t, "i"), "\u{304b}");
    assert_eq!(
        heard(&mut t, "compositionstart beforeinput input compositionend"),
        "compositionstart i; beforeinput(insertCompositionText) i; input(insertCompositionText) i; \
         beforeinput(insertCompositionText) i; input(insertCompositionText) i; compositionend i"
    );
}

#[test]
fn tab_walks_the_fields_of_a_blank_frame_and_leaves_it() {
    // Como en el navegador, el recorrido sale de la pestana.
    let mut t = Test::scripted();
    t.page.tab_leaves();
    let mut t = page_in(t, "<input id=a value=uno><textarea id=b></textarea><select id=s><option>x</option></select><input type=checkbox id=c>");
    click(&mut t, "a");
    let mut seen = Vec::new();
    for _ in 0..4 {
        t.key(Key::Tab);
        seen.push(active(&mut t));
    }
    assert_eq!(seen, ["b f", "s f", "c f", "body out"]);
    t.key_with(Key::Tab, SHIFT);
    assert_eq!(active(&mut t), "c f");
    for _ in 0..3 {
        t.key_with(Key::Tab, SHIFT);
    }
    // Al entrar con el tabulador el texto queda seleccionado.
    t.text("z");
    assert_eq!((active(&mut t), value(&mut t, "a")), ("a f".to_string(), "z".to_string()));
}

#[test]
fn checkboxes_and_radios_in_a_blank_frame() {
    let mut t = page("<input type=checkbox id=c><input type=radio name=r id=r1><input type=radio name=r id=r2><label id=l for=c>marca</label>");
    click(&mut t, "c");
    assert_eq!((active(&mut t), t.js("$('c').checked")), ("c f".to_string(), "true".to_string()));
    assert_eq!(heard(&mut t, "click input change"), "click c; input c; change c");
    t.key(Key::Space);
    assert_eq!(t.js("$('c').checked"), "false");
    click(&mut t, "l");
    assert_eq!(t.js("$('c').checked"), "true");
    click(&mut t, "r1");
    t.key(Key::Right);
    assert_eq!((active(&mut t), t.js("[$('r1').checked, $('r2').checked].join()")), ("r2 f".to_string(), "false,true".to_string()));
}

#[test]
fn a_select_in_a_blank_frame_answers_to_keys_and_mouse() {
    let mut t = page("<select id=s style='display:block;width:120px'><option>uno</option><option>dos</option><option>tres</option></select>");
    click(&mut t, "s");
    assert_eq!(active(&mut t), "s f");
    t.key(Key::Down).key(Key::Enter);
    assert_eq!(value(&mut t, "s"), "dos");
    assert_eq!(heard(&mut t, "input change"), "input s; change s");
    t.key(Key::Down);
    assert_eq!(value(&mut t, "s"), "tres");
    t.text("u");
    assert_eq!(value(&mut t, "s"), "uno");
    // La segunda fila de la lista desplegada.
    click(&mut t, "s");
    let r = rect(&mut t, "s");
    t.click((r[0] + 20.0) as i32, (r[1] + r[3] + 30.0) as i32);
    assert_eq!(value(&mut t, "s"), "dos");
    // Pulsar en la pagina cierra la lista: las flechas ya no son suyas.
    click(&mut t, "s");
    t.click_on("out");
    t.click(20, (r[1] + r[3] + 30.0) as i32);
    assert_eq!(value(&mut t, "s"), "dos");
    assert_eq!(active(&mut t), "body f");
}

/// Lo que los scripts ponen en los controles se ve y es sobre lo que se escribe, lo pongan antes o
/// despues de que el marco tenga vista; tambien la seleccion.
#[test]
fn what_scripts_put_in_frame_controls_is_what_the_user_edits() {
    let mut t = page("");
    t.js("const e = d.createElement('input'); e.id = 'i'; e.value = 'previo'; d.body.append(e); \
          const c = d.createElement('input'); c.type = 'checkbox'; c.id = 'c'; d.body.append(c); c.checked = true; 0");
    click(&mut t, "i");
    t.key(Key::End).text("!");
    assert_eq!(value(&mut t, "i"), "previo!");
    click(&mut t, "c");
    assert_eq!(t.js("$('c').checked"), "false");
    t.js("$('i').value = 'otro'; 0");
    click(&mut t, "i");
    t.key(Key::End).text("s");
    assert_eq!(value(&mut t, "i"), "otros");
    // `select()` y luego teclear sustituye.
    t.js("$('i').focus(); $('i').select(); 0");
    t.text("n");
    assert_eq!(value(&mut t, "i"), "n");
    t.js("$('i').value = 'abcd'; $('i').setSelectionRange(1, 3); 0");
    t.text("-");
    assert_eq!(value(&mut t, "i"), "a-d");
    // Una mascara que reescribe el valor al teclear.
    t.js("$('i').value = ''; $('i').oninput = () => $('i').value = $('i').value.toUpperCase(); 0");
    t.text("a").text("b");
    assert_eq!(value(&mut t, "i"), "AB");
}

#[test]
fn readonly_disabled_and_maxlength_hold_in_a_blank_frame() {
    let mut t = page("<input id=r readonly value=a><input id=x disabled value=b><input id=m maxlength=2>");
    click(&mut t, "r");
    t.text("z");
    assert_eq!((active(&mut t), value(&mut t, "r")), ("r f".to_string(), "a".to_string()));
    click(&mut t, "x");
    t.text("z");
    assert_eq!(value(&mut t, "x"), "b");
    click(&mut t, "m");
    t.text("1").text("2").text("3");
    assert_eq!(value(&mut t, "m"), "12");
}

/// Intro envia el formulario desde el marco, con su destino, y el `change` va delante.
#[test]
fn enter_submits_the_form_of_a_frame_field() {
    for (target, to) in [("", "frame"), ("_self", "frame"), ("_parent", "page"), ("_top", "_top")] {
        let mut t = page(&format!("<form action=/env target='{target}'><input id=q name=q></form>"));
        click(&mut t, "q");
        t.text("x").key(Key::Enter);
        t.settle();
        assert_eq!(heard(&mut t, "change submit"), "change q; submit form", "{target}");
        let key = t.host.frame_loads.first().map(|f| f.0);
        let page: Vec<_> = t.host.navigations.iter().map(|r| ("page".to_string(), r.url.clone())).collect();
        let frames = t.host.frame_navigations.iter().map(|(w, name, r)| {
            let to = if matches!(w, Some(WindowRef::Child(k)) if Some(*k) == key) { "frame".into() } else { name.clone() };
            (to, r.url.clone())
        });
        let asked: Vec<_> = page.into_iter().chain(frames).collect();
        assert_eq!(asked, [(to.to_string(), "https://example.test/env?q=x".to_string())], "{target}");
    }
    let mut t = page("<form action=/env onsubmit='return false'><input id=q name=q></form>");
    click(&mut t, "q");
    t.key(Key::Enter);
    t.settle();
    assert!(t.host.navigations.is_empty() && t.host.frame_navigations.is_empty());
}

/// El autorrelleno de contrasenas esta apagado en estos documentos: ni se ofrece nada en sus
/// campos, ni se rellenan, ni se avisa de lo que envian.
#[test]
fn passwords_of_a_blank_frame_are_neither_filled_nor_reported() {
    use sillar_engine::autofill::Role;
    let mut t = page(
        "<form action=/entrar method=post><input id=u name=u autocomplete=username><input id=p type=password name=p autocomplete=current-password><button>Entrar</button></form>",
    );
    click(&mut t, "u");
    t.text("ana");
    click(&mut t, "p");
    t.text("clave");
    assert_eq!(value(&mut t, "p"), "clave");
    assert!(t.host.autofill.iter().all(Option::is_none), "{:?}", t.host.autofill);
    let values = [(Role::Username, "otra".to_string()), (Role::CurrentPassword, "Secreta-1".to_string())];
    for id in 0..4 {
        assert_eq!(t.page.autofill(&mut t.host, id, &values), 0);
    }
    t.key(Key::Enter);
    t.settle();
    assert_eq!(t.host.frame_navigations.len(), 1);
    assert!(t.host.submitted.is_empty(), "{:?}", t.host.submitted);
}

/// Los campos que escribe `document.write`, y los de un marco dentro de otro.
#[test]
fn written_and_nested_blank_documents_have_their_fields() {
    let mut t = page("");
    t.js("d.open(); d.write('<body style=margin:0><input id=i value=w><select id=s><option>a<option selected>b</select><textarea id=a>tx</textarea>'); d.close(); 0");
    t.paint();
    click(&mut t, "i");
    t.key(Key::End).text("x");
    assert_eq!(t.js("[$('i').value, $('s').value, $('a').value].join()"), "wx,b,tx");
    let mut t = page("<iframe id=g style='display:block;border:0;width:200px;height:100px;margin-top:40px'></iframe>");
    t.js("var e = $('g').contentDocument; e.body.style.margin = '0'; e.body.innerHTML = '<input id=n>'; 0");
    t.paint();
    t.click(20, 50);
    t.text("hondo");
    assert_eq!(t.js("[e.getElementById('n').value, e.activeElement.id, d.activeElement.id, document.activeElement.id].join()"), "hondo,n,g,f");
    assert_eq!(t.host.text_input.last(), Some(&true));
}

/// El cursor sigue al desplazamiento del documento del marco y al del propio campo, y no asoma
/// cuando su campo no se ve.
#[test]
fn the_caret_follows_the_scrolling_of_a_blank_frame() {
    let red = |t: &mut Test| fills(&t.paint(), Color::rgb(255, 0, 0));
    let mut t =
        page("<div style='height:500px'></div><input id=i style='display:block;border:0;font-size:20px;caret-color:red'><div style='height:500px'></div>");
    t.js("w.scrollTo(0, 450); 0");
    t.settle();
    t.tick(0).paint();
    click(&mut t, "i");
    t.text("s");
    assert_eq!(value(&mut t, "i"), "s");
    let at = red(&mut t);
    assert!(at.len() == 1 && at[0].y >= 50.0 && at[0].y < 55.0, "{at:?}");
    t.js("w.scrollTo(0, 0); 0");
    t.tick(1000).paint();
    assert!(red(&mut t).is_empty());
    let mut t = page("<textarea id=a rows=2 style='display:block;font-size:20px;caret-color:red'>1\n2\n3\n4\n5\n6</textarea>");
    click(&mut t, "a");
    assert_eq!(red(&mut t).len(), 1);
    t.input(InputEvent::Wheel { x: 20, y: 10, dx: 0.0, dy: -2.0, precise: true, mods: Modifiers::default() });
    t.tick(1000).paint();
    assert_ne!(t.js("$('a').scrollTop"), "0");
    assert!(red(&mut t).is_empty());
}

/// Etiquetas, fechas, deslizadores, sugerencias, listas abiertas, `reset` y la validacion.
#[test]
fn the_other_controls_of_a_blank_frame_work_too() {
    let mut t = page(
        "<label id=l for=i style='display:block'>etiqueta</label><input id=i><br><input type=range id=g style='display:block;width:100px'>\
         <input type=date id=dt><br><input list=dl id=li><datalist id=dl><option value=manzana><option value=melon></datalist>\
         <select id=m multiple size=3 style='display:block;width:80px'><option id=o1>uno<option id=o2>dos<option id=o3>tres</select>\
         <form><input id=q required><button id=bt>go</button><button type=reset id=rs>r</button></form>",
    );
    click(&mut t, "l");
    t.text("1");
    assert_eq!((active(&mut t), value(&mut t, "i")), ("i f".to_string(), "1".to_string()));
    let r = rect(&mut t, "g");
    t.click((r[0] + r[2] - 2.0) as i32, (r[1] + r[3] / 2.0) as i32);
    t.key(Key::Left);
    assert_eq!(value(&mut t, "g"), "99");
    let r = rect(&mut t, "dt");
    t.click((r[0] + 8.0) as i32, (r[1] + r[3] / 2.0) as i32);
    for c in "12052024".chars() {
        t.text(&c.to_string());
    }
    assert_eq!(value(&mut t, "dt"), "2024-05-12");
    click(&mut t, "li");
    t.text("m").key(Key::Down).key(Key::Down).key(Key::Enter);
    assert_eq!(value(&mut t, "li"), "melon");
    let r = rect(&mut t, "m");
    t.click((r[0] + 10.0) as i32, (r[1] + r[3] / 2.0) as i32);
    assert_eq!(t.js("[...$('m').selectedOptions].map(o => o.id).join()"), "o2");
    click(&mut t, "bt");
    t.settle();
    assert_eq!((active(&mut t), t.host.frame_navigations.len()), ("q f".to_string(), 0));
    t.text("zz");
    click(&mut t, "rs");
    assert_eq!(value(&mut t, "q"), "");
}

/// Lo que un script puso en un documento que aun no tenia vista se ve y se edita cuando la tiene.
#[test]
fn values_set_before_the_frame_had_a_view_are_not_lost() {
    let mut t = page("");
    // Un marco nuevo: con el solo ejecutar el script nadie lo mide.
    t.js("var g = document.createElement('iframe'); g.style.cssText = 'position:absolute;left:0;top:0;border:0;width:300px;height:200px'; document.body.append(g); \
          var e = g.contentDocument; var i = e.createElement('input'); i.style.cssText = 'border:0;color:red;font-size:30px;width:200px'; i.value = 'MMMMMM'; e.body.style.margin = '0'; e.body.append(i); 0");
    let list = t.paint();
    let px = raster(&list, W, H);
    assert!((0..200).any(|x| (0..40).any(|y| pixel(&px, W, x, y) == (255, 0, 0))));
    t.click(20, 20);
    t.key(Key::End).text("!");
    assert_eq!(t.js("i.value"), "MMMMMM!");
}

/// Las opciones y el texto inicial que un script cambia despues llegan a lo que se ve y se usa.
#[test]
fn a_script_may_change_the_options_and_the_default_text_of_frame_controls() {
    let mut t = page("<select id=s><option>a</select><br><textarea id=a>uno</textarea>");
    t.js("$('s').innerHTML = '<option>x<option>y'; $('a').textContent = 'dos'; 0");
    t.paint();
    click(&mut t, "s");
    t.key(Key::Down).key(Key::Enter);
    assert_eq!(value(&mut t, "s"), "y");
    click(&mut t, "a");
    t.key_with(Key::End, Modifiers { ctrl: true, ..Default::default() }).text("!");
    assert_eq!(value(&mut t, "a"), "dos!");
    t.js("$('s').append(new w.Option('z')); $('s').options[0].remove(); 0");
    click(&mut t, "s");
    t.key(Key::Down).key(Key::Enter);
    assert_eq!(value(&mut t, "s"), "z");
}

/// Quitar una opcion, o el texto de un `<textarea>`, llega a lo que se ve y se usa.
#[test]
fn what_a_script_removes_leaves_the_frame_control() {
    let mut t = page("<select id=s><option>a<option>b<option>c</select><br><textarea id=a>uno</textarea>");
    t.js("$('s').options[1].remove(); $('a').textContent = ''; 0");
    t.paint();
    click(&mut t, "s");
    t.key(Key::Down).key(Key::Enter);
    assert_eq!(value(&mut t, "s"), "c");
    click(&mut t, "a");
    t.text("!");
    assert_eq!(value(&mut t, "a"), "!");
}

/// Al perder la ventana el teclado se cierra la lista que el marco tenia desplegada.
#[test]
fn leaving_the_window_closes_the_list_of_a_frame() {
    let mut t = page("<select id=s><option>a<option>b</select><input id=i style='position:absolute;left:300px;top:0;width:80px'>");
    click(&mut t, "s");
    t.input(InputEvent::Focus(false)).input(InputEvent::Focus(true));
    click(&mut t, "i");
    t.text("x");
    assert_eq!((active(&mut t), value(&mut t, "i")), ("i f".to_string(), "x".to_string()));
}

/// Una pulsacion que llega antes del primer pintado del marco encuentra ya lo que puso el script.
#[test]
fn input_that_beats_the_first_picture_of_a_frame_edits_what_the_script_put() {
    let mut t = page("");
    t.js("var g = document.createElement('iframe'); g.style.cssText = 'position:absolute;left:0;top:0;border:0;width:300px;height:200px'; document.body.append(g); \
          var e = g.contentDocument; e.body.style.margin = '0'; e.body.innerHTML = '<input style=\"border:0;width:200px;height:30px\">'; \
          var i = e.body.firstChild; i.value = 'ab'; 0");
    t.click(150, 10);
    t.text("!");
    assert_eq!(t.js("i.value"), "ab!");
}
