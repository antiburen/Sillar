//! Fallos de los campos frente a Chrome: cada prueba hace con el raton y el teclado lo que hace
//! una persona y mira lo que la pagina ve y lo que se enviaria.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;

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

#[test]
fn a_modified_click_on_an_anchor_opens_it_aside() {
    let mut t = page("<a id=a href='#parte'>ir</a><p id=parte>p</p>", "hashchange popstate");
    let ctrl = Modifiers { ctrl: true, shift: false, alt: false, meta: false };
    let shift = Modifiers { ctrl: false, shift: true, alt: false, meta: false };
    let r = t.rect("a");
    let (x, y) = ((r[0] + r[2] / 2.0) as i32, (r[1] + r[3] / 2.0) as i32);
    for (mods, disposition) in [(ctrl, Disposition::BackgroundTab), (shift, Disposition::NewWindow)] {
        t.click_with(x, y, MouseButton::Left, mods);
        assert_eq!(heard(&mut t), "");
        let n = t.host.navigations.last().unwrap();
        assert_eq!((n.url.as_str(), n.disposition), ("https://example.test/dir/page.html#parte", disposition));
        assert_eq!(t.js("location.hash"), "");
    }
    // Sin teclas se queda aqui.
    t.click_on("a");
    assert_eq!(heard(&mut t), "popstate:undefined hashchange:undefined");
    assert_eq!(t.js("location.hash"), "#parte");
    assert_eq!(t.host.navigations.len(), 2);
}

#[test]
fn a_slider_takes_pages_and_ends() {
    let mut t = page("<input type=range id=g><input type=range id=s max=10>", "input change");
    t.js("g.focus(); 0");
    for (key, value) in [(Key::PageUp, "60"), (Key::Home, "0"), (Key::End, "100"), (Key::PageDown, "90"), (Key::Left, "89")] {
        t.key(key);
        assert_eq!(heard(&mut t), "input:g change:g", "{value}");
        assert_eq!(t.js("g.value"), value);
    }
    // Sin `step` las flechas van de uno en uno.
    t.js("s.focus(); 0");
    t.key(Key::Right);
    assert_eq!(t.js("s.value"), "6");
}

#[test]
fn a_dragged_slider_keeps_the_pointer_and_commits_on_release() {
    let mut t = page("<input type=range id=g>", "pointerdown gotpointercapture input pointerup mouseup change lostpointercapture click");
    let r = t.rect("g");
    let (x, y) = ((r[0] + r[2] / 2.0) as i32, (r[1] + r[3] / 2.0) as i32);
    // Pulsar donde ya esta el tirador no cambia nada.
    t.click(x, y);
    assert_eq!(heard(&mut t), "pointerdown:g gotpointercapture:g pointerup:g mouseup:g lostpointercapture:g click:g/1");
    t.move_to(x, y);
    t.input(InputEvent::MouseDown { button: MouseButton::Left, x, y, clicks: 1, mods: Modifiers::default() });
    heard(&mut t);
    // Se suelta lejos del deslizador: sigue siendo suyo.
    t.input(InputEvent::MouseMove { x: x + 30, y: y + 80, left: true, mods: Modifiers::default() });
    t.input(InputEvent::MouseUp { button: MouseButton::Left, x: x + 30, y: y + 80, mods: Modifiers::default() });
    let heard = heard(&mut t);
    assert_eq!(heard, "gotpointercapture:g input:g pointerup:g mouseup:g change:g lostpointercapture:g click:g/1");
}

#[test]
fn a_disabled_slider_neither_moves_nor_takes_the_pointer() {
    let mut t =
        page("<input type=range id=g disabled><fieldset disabled><input type=range id=h></fieldset>", "gotpointercapture input change lostpointercapture");
    for id in ["g", "h"] {
        let r = t.rect(id);
        let (x, y) = ((r[0] + 10.0) as i32, (r[1] + r[3] / 2.0) as i32);
        t.input(InputEvent::MouseDown { button: MouseButton::Left, x, y, clicks: 1, mods: Modifiers::default() });
        t.input(InputEvent::MouseMove { x: x + 40, y, left: true, mods: Modifiers::default() });
        t.input(InputEvent::MouseUp { button: MouseButton::Left, x: x + 40, y, mods: Modifiers::default() });
        assert_eq!(heard(&mut t), "", "{id}");
        assert_eq!(t.js(&format!("{id}.value")), "50");
    }
}

#[test]
fn a_search_field_searches_and_escape_empties_it() {
    let mut t = page("<input type=search id=s value=ab><input id=x value=v>", "keydown input search change");
    t.click_on("s");
    t.key(Key::End).key(Key::Enter);
    assert_eq!(heard(&mut t), "keydown:s keydown:s search:s");
    t.text("c");
    heard(&mut t);
    t.key(Key::Escape);
    assert_eq!(heard(&mut t), "keydown:s input:s search:s");
    assert_eq!(t.js("s.value"), "");
    // Vacio, Escape no hace nada; en un campo de texto, tampoco.
    t.key(Key::Escape);
    assert_eq!(heard(&mut t), "keydown:s");
    t.click_on("x");
    heard(&mut t);
    t.key(Key::Escape);
    assert_eq!(heard(&mut t), "keydown:x");
    assert_eq!(t.js("x.value"), "v");
}

const SELECTS: &str = "<style>body { margin: 0 } select { font: 16px/20px monospace }</style>\
    <select id=s><option>alfa</option><option>beta</option><option>gamma</option></select>\
    <select id=m name=m multiple><option>uno</option><option>dos</option><option>tres</option></select>";

#[test]
fn an_open_list_takes_the_keys_and_typing_chooses() {
    let mut t = page(SELECTS, "keydown keypress keyup input change");
    // El primer clic la abre, tambien con scripts, y las teclas son de la lista.
    let closed = t.paint().items.len();
    t.click_on("s");
    heard(&mut t);
    assert!(t.paint().items.len() > closed, "la lista sigue abierta");
    t.key(Key::Down);
    assert_eq!(heard(&mut t), "");
    assert_eq!(t.js("s.value"), "alfa");
    t.key(Key::Enter);
    assert_eq!(heard(&mut t), "input:s change:s keyup:s");
    assert_eq!(t.js("s.value"), "beta");
    // Cerrada, se elige tecleando.
    t.text("g");
    assert_eq!(heard(&mut t), "keypress:s input:s change:s");
    assert_eq!(t.js("s.value"), "gamma");
    t.tick(2000);
    t.text("al");
    assert_eq!(t.js("s.value"), "alfa");
    // Abierta, lo tecleado la recorre; Escape o pulsar fuera se quedan con ello, como en Chrome, y
    // sin haber tecleado no cambian nada.
    t.tick(2000);
    t.click_on("s").text("b");
    heard(&mut t);
    assert_eq!(t.js("s.value"), "alfa");
    t.key(Key::Escape);
    assert_eq!(heard(&mut t), "input:s change:s keyup:s");
    assert_eq!(t.js("s.value"), "beta");
    t.click_on("s");
    heard(&mut t);
    t.key(Key::Escape);
    assert_eq!(heard(&mut t), "keyup:s");
    t.tick(2000);
    t.click_on("s").text("g").click(700, 500);
    assert_eq!(t.js("s.value"), "gamma");
}

#[test]
fn several_options_reach_the_page_with_ctrl_and_shift() {
    let mut t = page(SELECTS, "change");
    let r = t.rect("m");
    let (x, row) = ((r[0] + 10.0) as i32, |i: f32| (r[1] + 3.0 + i * 20.0 + 8.0) as i32);
    let mods = |ctrl, shift| Modifiers { ctrl, shift, alt: false, meta: false };
    let chosen = "[...m.selectedOptions].map(o => o.value).join(' ')";
    t.click(x, row(1.0));
    assert_eq!(t.js(chosen), "dos");
    t.click_with(x, row(2.0), MouseButton::Left, mods(true, false));
    assert_eq!(t.js(chosen), "dos tres");
    t.click_with(x, row(0.0), MouseButton::Left, mods(false, true));
    assert_eq!(t.js(chosen), "uno dos tres");
    heard(&mut t);
    t.key(Key::Down);
    assert_eq!(heard(&mut t), "change:m");
    assert_eq!(t.js(chosen), "dos");
    t.key_with(Key::Down, mods(false, true));
    assert_eq!(t.js(chosen), "dos tres");
}

#[test]
fn a_cancelled_keydown_chooses_nothing_in_a_select() {
    let mut t = page(SELECTS, "change");
    t.js("s.focus(); addEventListener('keydown', e => e.preventDefault()); 0");
    heard(&mut t);
    t.key(Key::Down);
    t.input(InputEvent::KeyDown { key: Key::Other, vk: 0x42, mods: Modifiers::default() });
    t.text("b");
    t.input(InputEvent::KeyUp { key: Key::Other, vk: 0x42, mods: Modifiers::default() });
    assert_eq!(heard(&mut t), "");
    assert_eq!(t.js("s.value"), "alfa");
}

#[test]
fn two_quick_ctrl_clicks_on_a_row_put_it_and_take_it_back() {
    let mut t = page(SELECTS, "change");
    let r = t.rect("m");
    let (x, y) = ((r[0] + 10.0) as i32, (r[1] + 31.0) as i32);
    let mods = Modifiers { ctrl: true, ..Modifiers::default() };
    for (clicks, chosen) in [(1, "1"), (2, "0"), (3, "1")] {
        t.input(InputEvent::MouseDown { button: MouseButton::Left, x, y, clicks, mods });
        t.input(InputEvent::MouseUp { button: MouseButton::Left, x, y, mods });
        assert_eq!(t.js("m.selectedOptions.length"), chosen, "{clicks}");
    }
}

#[test]
fn a_link_opened_aside_runs_no_script_and_has_no_opener() {
    let mut t = page(
        "<a id=j href='javascript:void(window.ran = 1)' style='display:block'>js</a>\
         <a id=o rel=opener target=_blank href=otra style='display:block'>o</a><a id=m href=mas>m</a>",
        "",
    );
    let at = |t: &mut Test, id: &str| {
        let r = t.rect(id);
        ((r[0] + 2.0) as i32, (r[1] + r[3] / 2.0) as i32)
    };
    let mods = |ctrl, shift, meta| Modifiers { ctrl, shift, alt: false, meta };
    let (x, y) = at(&mut t, "j");
    t.click_with(x, y, MouseButton::Left, mods(true, false, false));
    t.click_with(x, y, MouseButton::Left, mods(false, true, false));
    assert!(t.host.navigations.is_empty());
    assert_eq!(t.js("window.ran || 0"), "0");
    let (x, y) = at(&mut t, "o");
    t.click(x, y);
    // Un `_blank` con `rel=opener` lo abre el navegador como una ventana con nombre.
    assert!(t.host.frame_navigations.last().unwrap().2.opener);
    for m in [mods(true, false, false), mods(false, true, false)] {
        t.click_with(x, y, MouseButton::Left, m);
        assert!(!t.host.navigations.last().unwrap().opener);
    }
    // La tecla de Windows no abre aparte.
    let (x, y) = at(&mut t, "m");
    t.click_with(x, y, MouseButton::Left, mods(false, false, true));
    assert_eq!(t.host.navigations.last().unwrap().disposition, Disposition::CurrentTab);
}

#[test]
fn enter_in_a_search_field_searches_after_submitting() {
    let mut t = page(
        "<form id=f><input type=search id=s><button id=b>ir</button></form><script>f.onsubmit = e => e.preventDefault();</script>",
        "keypress change click submit search",
    );
    t.click_on("s").text("a");
    heard(&mut t);
    t.key(Key::Enter);
    assert_eq!(heard(&mut t), "keypress:s change:s click:b/0 submit:f search:s");
    t.key(Key::Enter);
    assert_eq!(heard(&mut t), "keypress:s click:b/0 submit:f search:s");
}

#[test]
fn an_option_checked_rule_follows_the_choice() {
    let mut t = page(
        "<style>option:checked { font-weight: 700 }</style><select id=m multiple><option>a</option><option>b</option><option>c</option></select>\
         <select id=s><option>x</option><option id=y>y</option></select>",
        "",
    );
    let bold = "[...document.querySelectorAll('option')].map(o => getComputedStyle(o).fontWeight === '700' ? 1 : 0).join('')";
    assert_eq!(t.js(bold), "00010");
    t.click_on("m");
    assert_eq!(t.js(bold).matches('1').count(), 2);
    t.js("m.options[0].selected = false; m.options[1].selected = false; m.options[2].selected = true; s.selectedIndex = 1; 0");
    assert_eq!(t.js(bold), "00101");
    t.js("m.options[1].remove(); y.remove(); 0");
    assert_eq!(t.js(bold), "011");
}

/// Como en Chrome: solo lo que abre el propio clic con Ctrl o Mayus queda sin `opener`, no lo que
/// pida un script mientras esas teclas siguen apretadas.
#[test]
fn what_a_script_opens_keeps_its_opener_whatever_keys_are_down() {
    let mut t = page(
        "<style>input, button { display: block }</style><form id=f target=w action=envio><input type=submit id=s></form>\
         <a id=l target=v href=enlace>l</a><button id=b>b</button><input id=i>\
         <script>const act = [() => f.submit(), () => f.requestSubmit(), () => l.click()]; let n = 0;\
         b.onclick = () => act[n++ % 3](); i.onkeydown = () => act[n++ % 3](); \
         setTimeout(() => {}, 0);</script>",
        "",
    );
    let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
    let shift = Modifiers { shift: true, ..Modifiers::default() };
    let kept = |t: &mut Test| {
        t.settle();
        std::mem::take(&mut t.host.frame_navigations).last().is_some_and(|n| n.2.opener)
    };
    for mods in [ctrl, shift] {
        for _ in 0..3 {
            let r = t.rect("b");
            t.click_with((r[0] + 2.0) as i32, (r[1] + 2.0) as i32, MouseButton::Left, mods);
            assert!(kept(&mut t));
        }
        t.click_on("i");
        for _ in 0..3 {
            t.key_with(Key::Other, mods);
            assert!(kept(&mut t));
        }
    }
    // Mas tarde, con la tecla todavia apretada.
    t.js("i.onkeydown = () => setTimeout(() => f.submit(), 100); 0");
    t.input(InputEvent::KeyDown { key: Key::Other, vk: 0, mods: shift });
    t.tick(200);
    assert!(kept(&mut t));
    // El boton de envio pulsado por el usuario con Ctrl si: aparte y sin `opener`.
    let r = t.rect("s");
    let (x, y) = ((r[0] + 2.0) as i32, (r[1] + 2.0) as i32);
    t.click(x, y);
    assert!(kept(&mut t));
    t.click_with(x, y, MouseButton::Left, ctrl);
    t.settle();
    let last = t.host.navigations.last().expect("se abre aparte");
    assert!(!last.opener);
    assert_eq!(last.disposition, Disposition::BackgroundTab);
}

#[test]
fn options_and_rows_read_one_by_one_follow_the_tree() {
    let mut t = page("<select id=s multiple><optgroup id=g><option>a</option></optgroup></select><table id=t><tbody id=y><tr></tr></tbody></table>", "");
    let n = "s.options.length + ' ' + [...s.options].map(o => o.text).join('') + ' ' + t.rows.length";
    t.js("window.o = s.options; window.r = t.rows; o[0]; r[0]; 0");
    assert_eq!(t.js(n), "1 a 1");
    t.js("o[0].selected = true; g.append(new Option('b')); y.insertRow(); 0");
    assert_eq!(t.js("o.length + ' ' + o[1].text + ' ' + r.length"), "2 b 2");
    t.js("g.remove(); y.remove(); 0");
    assert_eq!(t.js("o.length + ' ' + r.length"), "0 0");
}
