//! `EditContext` con el teclado y el IME del motor: que se avisa, en que orden y a quien, sin que
//! el documento cambie.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;

/// Cada aviso: en el elemento, `beforeinput:tipo:texto` (`+` si se puede impedir, `/n` rangos); en
/// el `EditContext`, `tu:[desde,hasta]texto@inicio,fin`, formatos, limites y composicion.
const PAGE: &str = "<!DOCTYPE html><meta charset=utf-8><body style='margin:0'>
<div id=h style='width:200px;height:40px'>ab</div><canvas id=c width=200 height=50 style='display:block'></canvas>
<button id=o>o</button><div style='height:3000px'></div><script>
var L = [], ec = new EditContext(), painted = new EditContext();
h.editContext = ec; c.editContext = painted;
for (const k of ['keypress', 'beforeinput', 'textInput', 'input', 'paste', 'compositionstart'])
  addEventListener(k, e => {
    if (e.target instanceof EditContext) return;
    L.push(k === 'beforeinput' ? 'bi:' + e.inputType + ':' + e.data + (e.cancelable ? '+' : '') + '/' + e.getTargetRanges().length : k);
  }, true);
for (const x of [ec, painted]) {
  x.ontextupdate = e => L.push(`tu:[${e.updateRangeStart},${e.updateRangeEnd}]${e.text}@${e.selectionStart},${e.selectionEnd}`);
  x.ontextformatupdate = e => L.push('tf:' + e.getTextFormats().map(f => f.rangeStart + '-' + f.rangeEnd + f.underlineStyle).join());
  x.oncharacterboundsupdate = e => L.push(`cb:${e.rangeStart}-${e.rangeEnd}`);
  x.oncompositionstart = e => L.push('cs:' + e.data);
  x.oncompositionend = e => L.push('ce:' + e.data);
}
</script>";

fn page(setup: &str) -> Test {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.js(&format!("{setup}; L.length = 0; 0"));
    t
}

fn log(t: &mut Test) -> String {
    t.js("L.splice(0).join(' ')")
}

fn ctrl() -> Modifiers {
    Modifiers { ctrl: true, ..Modifiers::default() }
}

fn preedit(t: &mut Test, text: &str) {
    t.input(InputEvent::ImePreedit { text: text.into(), cursor: Some(text.len()) });
}

#[test]
fn typing_updates_the_context_and_leaves_the_document() {
    let mut t = page("h.focus()");
    t.text("x");
    assert_eq!(log(&mut t), "keypress bi:insertText:x+/1 tu:[0,0]x@1,1");
    t.text("yz");
    assert_eq!(log(&mut t), "bi:insertText:yz+/1 tu:[1,1]yz@3,3");
    assert_eq!(t.js("[ec.text, h.innerHTML, ec.selectionStart, h.isContentEditable, h.matches(':read-write')].join()"), "xyz,ab,3,true,true");
    // Sobre lo elegido por la pagina.
    t.js("ec.updateSelection(2, 0); 0");
    t.text("Q");
    assert_eq!(log(&mut t), "keypress bi:insertText:Q+/1 tu:[0,2]Q@1,1");
    assert_eq!(t.js("ec.text"), "Qz");
}

#[test]
fn cancelling_keypress_or_beforeinput_stops_the_update() {
    let mut t = page(
        "h.focus(); var stop = 'beforeinput'; for (const k of ['keypress', 'beforeinput']) addEventListener(k, e => { if (k === stop) e.preventDefault() })",
    );
    t.text("x");
    assert_eq!(log(&mut t), "keypress bi:insertText:x+/1");
    t.js("stop = 'keypress'; 0");
    t.text("x");
    assert_eq!(log(&mut t), "keypress");
    assert_eq!(t.js("ec.text"), "");
}

#[test]
fn delete_enter_and_format_keys() {
    let mut t = page("h.focus(); ec.updateText(0, 0, 'hello world \\u{1F468}\\u200D\\u{1F469}!'); ec.updateSelection(17, 17)");
    // La pareja unida es una letra: 5 unidades de una vez.
    t.key(Key::Backspace);
    assert_eq!(log(&mut t), "bi:deleteContentBackward:null+/0 tu:[12,17]@12,12");
    t.key_with(Key::Backspace, ctrl());
    assert_eq!(log(&mut t), "bi:deleteWordBackward:null+/0 tu:[6,12]@6,6");
    t.js("ec.updateSelection(0, 0); 0");
    t.key(Key::Delete);
    assert_eq!(log(&mut t), "bi:deleteContentForward:null+/0 tu:[0,1]@0,0");
    t.key_with(Key::Delete, ctrl());
    assert_eq!(log(&mut t), "bi:deleteWordForward:null+/0 tu:[0,5]@0,0");
    assert_eq!(t.js("ec.text"), "!");
    // Partir la linea y el formato se avisan, pero el texto es de la pagina.
    t.key(Key::Enter);
    assert_eq!(log(&mut t), "keypress bi:insertParagraph:null+/1");
    t.key_with(Key::Enter, Modifiers { shift: true, ..Modifiers::default() });
    assert_eq!(log(&mut t), "keypress bi:insertLineBreak:null+/1");
    t.input(InputEvent::KeyDown { key: Key::Other, vk: 0x42, mods: ctrl() });
    assert_eq!(log(&mut t), "bi:formatBold:null+/1");
    assert_eq!(t.js("ec.text + h.innerHTML"), "!ab");
}

#[test]
fn a_canvas_with_a_context_takes_the_keyboard_and_does_not_scroll() {
    let mut t = page("0");
    // Al enfocarlo no recibe un cursor del documento.
    assert_eq!(t.js("getSelection().removeAllRanges(); c.focus(); c.blur(); c.focus(); getSelection().rangeCount"), "0");
    t.js("c.blur(); 0");
    t.click_on("c");
    assert_eq!(t.js("document.activeElement.id"), "c");
    log(&mut t);
    t.text("k");
    assert_eq!(log(&mut t), "keypress bi:insertText:k+/0 tu:[0,0]k@1,1");
    t.key(Key::Enter);
    assert_eq!(log(&mut t), "keypress bi:insertLineBreak:null+/0");
    for key in [Key::Down, Key::End, Key::Space] {
        t.key(key);
    }
    t.tick(1000);
    assert_eq!(t.js("scrollY + ' ' + painted.selectionStart"), "0 1");
    // Sin el, las teclas vuelven a ser de la pagina.
    t.js("c.editContext = null; document.activeElement.blur(); 0");
    t.key(Key::Down);
    t.tick(1000);
    assert_ne!(t.js("scrollY"), "0");
}

#[test]
fn composition_goes_to_the_context() {
    let mut t = page("h.focus(); ec.updateText(0, 0, 'ab'); ec.updateSelection(2, 2)");
    preedit(&mut t, "n");
    assert_eq!(log(&mut t), "cs: bi:insertCompositionText:n/0 tu:[2,2]n@3,3 tf:2-3solid cb:2-3");
    t.input(InputEvent::ImePreedit { text: "ni".into(), cursor: Some(1) });
    assert_eq!(log(&mut t), "bi:insertCompositionText:ni/0 tu:[2,3]ni@3,3 tf:2-4solid cb:2-4");
    t.input(InputEvent::ImeCommit("\u{4F60}".into()));
    t.input(InputEvent::ImeEnd);
    assert_eq!(log(&mut t), "bi:insertCompositionText:\u{4F60}/0 tu:[2,4]\u{4F60}@3,3 tf: cb:2-3 ce:\u{4F60}");
    assert_eq!(t.js("ec.text"), "ab\u{4F60}");
    // Cancelada: se quita lo provisional.
    preedit(&mut t, "h");
    log(&mut t);
    t.input(InputEvent::ImeEnd);
    assert_eq!(log(&mut t), "bi:insertCompositionText:/0 tu:[3,4]@3,3 tf: cb:3-3 ce:");
    assert_eq!(t.js("ec.text"), "ab\u{4F60}");
    // Un texto definitivo sin composicion es teclear.
    t.input(InputEvent::ImeCommit("z".into()));
    assert_eq!(log(&mut t), "bi:insertText:z+/1 tu:[3,3]z@4,4");
}

#[test]
fn composition_ends_when_focus_or_the_context_goes_away() {
    for leave in ["click", "o.focus()", "h.editContext = null", "h.remove()"] {
        let mut t = page("h.focus()");
        preedit(&mut t, "n");
        log(&mut t);
        if leave == "click" {
            t.click_on("o");
        } else {
            t.js(&format!("{leave}; 0"));
        }
        // El siguiente evento del IME, si llega, ya no es del contexto.
        t.input(InputEvent::ImeEnd);
        assert_eq!(log(&mut t), "tf: ce:n", "{leave}");
        assert_eq!(t.js("ec.text"), "n", "{leave}");
    }
}

#[test]
fn paste_drop_and_undo_are_only_announced() {
    let mut t = page("h.focus(); ec.updateText(0, 0, 'q')");
    let data = Clipboard { text: Some("zz".into()), html: None, image: None };
    t.page.edit(&mut t.host, EditCommand::Paste, 1, Some(&data));
    assert_eq!(log(&mut t), "paste bi:insertFromPaste:null+/1");
    t.page.edit(&mut t.host, EditCommand::Undo, 2, None);
    assert_eq!(log(&mut t), "bi:historyUndo:null+/0");
    assert_eq!(t.js("ec.text + h.innerHTML"), "qab");
    // En un `canvas` tambien.
    t.js("c.focus(); 0");
    log(&mut t);
    t.page.edit(&mut t.host, EditCommand::Paste, 3, Some(&data));
    assert_eq!(log(&mut t), "paste bi:insertFromPaste:null+/0");
}

#[test]
fn a_field_inside_keeps_its_own_typing() {
    let mut t = page("h.innerHTML = '<input id=i>'; h.firstChild.focus()");
    t.text("x");
    assert_eq!(log(&mut t), "keypress bi:insertText:x+/0 textInput input");
    assert_eq!(t.js("h.firstChild.value + ':' + ec.text"), "x:");
}

#[test]
fn the_system_is_told_where_the_page_writes() {
    let mut t = page("h.focus()");
    // El sistema se entera al pintar, como tras cualquier tarea.
    let last = |t: &mut Test| {
        t.paint();
        (t.host.text_input.last().copied(), t.host.carets.last().map(|r| (r.x, r.y, r.h)))
    };
    // Sin limites, la caja del editor.
    assert_eq!(last(&mut t), (Some(true), Some((0, 0, 40))));
    t.js("ec.updateControlBounds(new DOMRect(3, 4, 100, 30)); 0");
    assert_eq!(last(&mut t), (Some(true), Some((3, 4, 30))));
    t.js("ec.updateSelectionBounds(new DOMRect(50, 6, 1, 20)); 0");
    assert_eq!(last(&mut t), (Some(true), Some((50, 6, 20))));
    // Componiendo, el caracter en el que empieza.
    t.js("ec.oncharacterboundsupdate = e => ec.updateCharacterBounds(e.rangeStart, [new DOMRect(70, 8, 9, 18)]); 0");
    preedit(&mut t, "n");
    assert_eq!(last(&mut t), (Some(true), Some((70, 8, 18))));
    t.input(InputEvent::ImeCommit("n".into()));
    assert_eq!(last(&mut t), (Some(true), Some((50, 6, 20))));
    t.js("o.focus(); 0");
    assert_eq!(last(&mut t).0, Some(false));
}

#[test]
fn a_context_works_in_a_frame_and_moves_with_its_element() {
    let mut t = page("var f = document.body.appendChild(document.createElement('iframe'))");
    // Uno de la pagina puesto en el elemento de un marco.
    t.js(
        "var x = f.contentDocument.body.appendChild(f.contentDocument.createElement('div')); h.editContext = null; x.editContext = ec; f.focus(); x.focus(); 0",
    );
    t.settle();
    log(&mut t);
    t.text("a");
    assert_eq!(t.js("ec.text + ' ' + (ec.attachedElements()[0] === x)"), "a true");
    // Y uno que se lleva a otro documento sigue con el suyo.
    t.js("var y = h; x.editContext = null; y.editContext = ec; f.contentDocument.body.appendChild(y); f.focus(); y.focus(); 0");
    t.settle();
    t.text("b");
    assert_eq!(t.js("ec.text + ' ' + (y.editContext === ec) + ' ' + (ec.attachedElements()[0] === y)"), "ab true true");
}

/// Arrastra lo elegido de `from` y lo suelta en `to`, como lo lleva el navegador.
fn drag_selection(t: &mut Test, from: &str, to: &str) {
    // Sobre la primera linea de texto, no en el centro de la caja.
    let [x, y, ..] = t.rect(from);
    let (x, y) = (x as i32 + 4, y as i32 + 8);
    let mods = Modifiers::default();
    t.move_to(x, y);
    t.input(InputEvent::MouseDown { button: MouseButton::Left, x, y, clicks: 1, mods });
    t.input(InputEvent::MouseMove { x: x + 8, y, left: true, mods });
    let offer = t.host.dragged.pop().expect("empezo un arrastre");
    let [x, y, ..] = t.rect(to);
    let (x, y) = (x as i32 + 40, y as i32 + 8);
    let step = sillar_drag::Tell::Step { x, y, mods: Default::default(), source: true, over: true, offer: offer.clone() };
    t.page.drag(&mut t.host, step);
    let effect = t.page.drag(&mut t.host, sillar_drag::Tell::Drop { x, y, mods: Default::default(), offer });
    t.page.drag(&mut t.host, sillar_drag::Tell::End { x, y, mods: Default::default(), effect });
}

#[test]
fn dragging_never_takes_text_out_of_the_painted_editor() {
    let other = "var e = document.body.insertBefore(document.createElement('div'), h); e.id = 'e'; e.contentEditable = 'true';
        e.textContent = 'mueve'; e.style.cssText = 'width:200px;height:40px'";
    // De un editable a el: se quita del origen y a el solo se le avisa.
    let mut t = page(other);
    t.host.drags = true;
    t.js("getSelection().selectAllChildren(e); L.length = 0; 0");
    drag_selection(&mut t, "e", "h");
    assert_eq!(log(&mut t), "bi:deleteByDrag:null+/1 input bi:insertFromDrop:null+/1");
    assert_eq!(t.js("[e.textContent, h.textContent, ec.text, document.activeElement.id].join()"), ",ab,,h");
    // Y si la pagina se lleva el foco al recibirlo, tampoco se escribe en el.
    let mut t = page(other);
    t.host.drags = true;
    t.js("h.onfocus = () => e.focus(); getSelection().selectAllChildren(e); 0");
    drag_selection(&mut t, "e", "h");
    assert_eq!(t.js("[h.textContent, ec.text].join()"), "ab,");
    // De el a un editable: se copia.
    let mut t = page(other);
    t.host.drags = true;
    t.js("getSelection().selectAllChildren(h); L.length = 0; 0");
    drag_selection(&mut t, "h", "e");
    assert_eq!(t.js("h.textContent + ':' + e.textContent.length"), "ab:7");
}
