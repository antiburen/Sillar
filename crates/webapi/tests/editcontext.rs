//! La API de `EditContext` desde los guiones: conversiones, errores, limites y que no usa nada de
//! la pagina. El teclado y el IME se prueban en `crates/engine/tests/edit_context.rs`.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::*;

const HTML: &str = "<!DOCTYPE html><html><head></head><body><div id=d></div><ul id=u></ul></body></html>";

fn page() -> Window {
    let mut w = window_with_shared(HTML, WindowOptions { url: "https://example.test/".into(), ..Default::default() }, Default::default()).0;
    js(&mut w, "var T = f => { try { return String(f()) } catch (e) { return e.name } }; ''");
    w
}

#[test]
fn the_text_and_the_selection_follow_web_idl() {
    let mut w = page();
    assert_eq!(
        js(&mut w, "var e = new EditContext({ text: 'abc', selectionStart: 10, selectionEnd: 20 }); [e.text, e.selectionStart, e.selectionEnd].join()"),
        "abc,3,3"
    );
    assert_eq!(js(&mut w, "e.updateSelection(7, 1); [e.selectionStart, e.selectionEnd].join()"), "3,1");
    // Desde mayor que hasta: se cambian; fuera del texto: se recorta.
    assert_eq!(js(&mut w, "e.updateText(10, 1, 'h'); e.text"), "ah");
    // -1 es el mayor `unsigned long`: desde 0 hasta el final.
    assert_eq!(js(&mut w, "e.updateText(-1, 0, 'z'); e.text"), "z");
    assert_eq!(js(&mut w, "var f = new EditContext(); f.updateText(6, 0, 'abcdef'); f.text + f.selectionStart"), "abcdef0");
    assert_eq!(
        js(&mut w, "T(() => e.updateText(0, 1)) + ' ' + T(() => e.updateText(0, 1, Symbol())) + ' ' + T(() => new EditContext(3))"),
        "TypeError TypeError TypeError"
    );
    assert_eq!(js(&mut w, "[EditContext.length, TextFormat.length, TextUpdateEvent.length, EditContext.prototype.updateText.length].join()"), "0,0,1,3");
    assert_eq!(
        js(&mut w, "String(e) + (e instanceof EventTarget) + T(() => Object.getOwnPropertyDescriptor(EditContext.prototype, 'text').get.call({}))"),
        "[object EditContext]trueTypeError"
    );
}

#[test]
fn bounds_take_only_dom_rects_and_give_copies() {
    let mut w = page();
    js(&mut w, "var e = new EditContext(); ''");
    for m in ["updateControlBounds", "updateSelectionBounds"] {
        assert_eq!(
            js(&mut w, &format!("[undefined, 42, {{ x: 1 }}, new DOMRectReadOnly()].map(v => T(() => e.{m}(v))).join()")),
            "TypeError,TypeError,TypeError,TypeError"
        );
        assert_eq!(js(&mut w, &format!("T(() => e.{m}(new DOMRect(1, 2, 3, 4)))")), "undefined");
    }
    assert_eq!(
        js(
            &mut w,
            "var r = new DOMRect(1, 2, 3, 4); e.updateCharacterBounds(5, [r]); r.x = 9; var a = e.characterBounds(), b = e.characterBounds(); [e.characterBoundsRangeStart, a.length, a === b, a[0] === b[0], a[0].x, a[0].height].join()"
        ),
        "5,1,false,false,1,4"
    );
    assert_eq!(
        js(&mut w, "T(() => e.updateCharacterBounds(0, 1)) + T(() => e.updateCharacterBounds(0, [1])) + e.characterBounds().length"),
        "TypeErrorTypeError1"
    );
}

#[test]
fn only_one_element_of_a_name_that_admits_it_holds_a_context() {
    let mut w = page();
    js(&mut w, "var e = new EditContext(); ''");
    assert_eq!(js(&mut w, "d.editContext === null && u.editContext === null"), "true");
    assert_eq!(js(&mut w, "T(() => u.editContext = e) + T(() => u.editContext = null)"), "NotSupportedErrorNotSupportedError");
    assert_eq!(js(&mut w, "T(() => d.editContext = 3) + T(() => d.editContext = new EventTarget())"), "TypeErrorTypeError");
    assert_eq!(
        js(&mut w, "d.editContext = e; d.editContext = e; [d.editContext === e, e.attachedElements().length, e.attachedElements()[0] === d].join()"),
        "true,1,true"
    );
    assert_eq!(js(&mut w, "var c = document.createElement('canvas'); T(() => c.editContext = e)"), "NotSupportedError");
    // Otro en el mismo elemento suelta el primero, que ya puede ir a otro.
    assert_eq!(
        js(
            &mut w,
            "var other = new EditContext(); d.editContext = other; c.editContext = e; [e.attachedElements()[0] === c, other.attachedElements()[0] === d].join()"
        ),
        "true,true"
    );
    assert_eq!(js(&mut w, "d.editContext = undefined; [d.editContext, other.attachedElements().length, d.isContentEditable].join()"), ",0,false");
    assert_eq!(
        js(&mut w, "['my-el', 'span', 'h1'].map(n => T(() => { document.createElement(n).editContext = new EditContext(); return 'ok' })).join()"),
        "ok,ok,ok"
    );
}

#[test]
fn the_host_is_an_editing_host_that_commands_leave_alone() {
    let mut w = page();
    assert_eq!(
        js(
            &mut w,
            "d.innerHTML = 'abc<p>p</p>'; d.editContext = new EditContext(); var seen = 0; d.editContext.ontextupdate = () => seen++; d.focus();
            [d.isContentEditable, d.firstElementChild.isContentEditable, d.matches(':read-write'), document.activeElement === d].join()"
        ),
        "true,true,true,true"
    );
    assert_eq!(
        js(
            &mut w,
            "getSelection().setBaseAndExtent(d.firstChild, 0, d.firstChild, 2);
            var r = ['insertText', 'bold', 'delete', 'undo'].map(c => document.queryCommandEnabled(c) + ':' + document.execCommand(c, false, 'z')).join();
            r + ' ' + d.innerHTML + ' ' + document.queryCommandState('bold') + '[' + document.queryCommandValue('foreColor') + ']' + seen"
        ),
        "false:false,false:false,false:false,false:false abc<p>p</p> false[]0"
    );
}

#[test]
fn the_events_can_be_made_by_the_page() {
    let mut w = page();
    assert_eq!(
        js(
            &mut w,
            "var u = new TextUpdateEvent('q', { text: 'a', updateRangeEnd: 2, selectionStart: -1, bubbles: true });
            [u.type, u.text, u.updateRangeStart, u.updateRangeEnd, u.selectionStart, u.bubbles, u.isTrusted, u instanceof Event].join()"
        ),
        "q,a,0,2,4294967295,true,false,true"
    );
    assert_eq!(
        js(
            &mut w,
            "var f = new TextFormat({ rangeStart: 1, rangeEnd: 2, underlineStyle: 'wavy' }); var v = new TextFormatUpdateEvent('t', { textFormats: [f] });
            var b = new CharacterBoundsUpdateEvent('c', { rangeEnd: 3 });
            [f.rangeStart, f.rangeEnd, f.underlineStyle, f.underlineThickness, v.getTextFormats()[0] === f, v.getTextFormats() === v.getTextFormats(), b.rangeStart, b.rangeEnd].join()"
        ),
        "1,2,wavy,none,true,false,0,3"
    );
    assert_eq!(
        js(
            &mut w,
            "T(() => new TextFormat({ underlineStyle: 'x' })) + T(() => new TextFormatUpdateEvent('t', { textFormats: [1] })) + T(() => new TextUpdateEvent())"
        ),
        "TypeErrorTypeErrorTypeError"
    );
}

#[test]
fn the_script_uses_nothing_of_the_page() {
    let traps = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/common/traps.js")).unwrap();
    let mut w = page();
    // Lo que la prueba llama despues, de antes: que no cuente como del guion.
    js(&mut w, "const set = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'editContext').set, R = DOMRect; ''");
    js(&mut w, &traps);
    js(&mut w, "spy(['EditContext', 'TextFormat', 'TextUpdateEvent', 'TextFormatUpdateEvent', 'CharacterBoundsUpdateEvent']); ''");
    assert_eq!(
        js(
            &mut w,
            "var e = new EditContext(); e.ontextupdate = () => {}; Ap(set, d, [e]); e.updateText(0, 0, 'abc'); e.updateSelection(1, 2);
            const r = new R(1, 2, 3, 4); e.updateControlBounds(r); e.updateSelectionBounds(r); e.updateCharacterBounds(0, [r]); e.characterBounds();
            e.attachedElements(); Ap(set, d, [null]); new TextFormat(); new TextUpdateEvent('a'); new TextFormatUpdateEvent('b'); new CharacterBoundsUpdateEvent('c'); on = false; String(seen)"
        ),
        ""
    );
}
