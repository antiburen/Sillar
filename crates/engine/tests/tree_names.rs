//! Nombres con alcance de arbol (css-scoping-1): el `@keyframes` de un `animation-name` se busca
//! en el arbol de la regla que lo declaro y despues en los de sus anfitriones.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// Cada `@keyframes` fija un `margin-left` distinto y las animaciones van paradas en su inicio:
/// el valor calculado dice cual se uso, y 0 que ninguno.
const HELPERS: &str = "
var A = ' 100s paused';
function kf(n, px) { return '@keyframes ' + n + ' { from, to { margin-left: ' + px + 'px } }'; }
function css(text, parent) { var s = document.createElement('style'); s.textContent = text; parent.appendChild(s); return s; }
function sheet(text) { var s = new CSSStyleSheet(); s.replaceSync(text); return s; }
function add(parent, attrs, tag) { var e = document.createElement(tag || 'div'); for (var k in attrs || {}) e.setAttribute(k, attrs[k]); return parent.appendChild(e); }
function host(id, parent) { var h = add(parent || document.body, id ? { id: id } : {}); h.attachShadow({ mode: 'open' }); return h; }
function ml(e, p) { return parseFloat(getComputedStyle(e, p).marginLeft); }
";

fn page() -> Test {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><head></head><body>");
    t.js(&format!("{HELPERS} 0"));
    t
}

#[test]
fn each_rule_looks_up_its_keyframes_from_its_own_tree() {
    let mut t = page();
    t.js("
        css(kf('only-doc', 1) + kf('shared-name', 2) +
            '#h1::part(p1) { animation: shared-name' + A + ' } #h1::part(p2) { animation: only-shadow' + A + ' }' +
            '.light { animation: only-shadow' + A + ' }' +
            '#h1 > .by-var { animation-name: var(--n); animation-duration: 100s; animation-play-state: paused }', document.head);
        var h1 = host('h1'), s1 = h1.shadowRoot;
        css(kf('shared-name', 3) + kf('only-shadow', 4) + kf('twice', 6) +
            ':host { --n: shared-name } .a { animation: shared-name' + A + ' } .d { animation: only-doc' + A + ' } .s { animation: only-shadow' + A + ' }' +
            '.ad { animation: adopted' + A + ' } .o { animation: twice' + A + ' } .b::before { content: \"x\"; animation: shared-name' + A + ' }' +
            '.p { animation-name: shared-name } .h { animation-name: inherit; animation-duration: 100s; animation-play-state: paused }' +
            'slot[name=x]::slotted(.sa) { animation: shared-name' + A + ' } ::slotted(.ss) { animation: only-shadow' + A + ' }', s1);
        var shared = sheet(kf('adopted', 5) + kf('twice', 7));
        s1.adoptedStyleSheets = [shared];
        add(s1, { name: 'x' }, 'slot');
        add(s1, {}, 'slot');
        var h2 = host('h2'), h3 = host('h3'), h4 = host('h4'), h5 = host('h5'), h6 = host('h6'), h7 = host('h7');
        css(':host { animation: shared-name' + A + ' }' + kf('shared-name', 3), h2.shadowRoot);
        css(':host { animation: only-shadow' + A + ' }' + kf('only-shadow', 4), h3.shadowRoot);
        h4.setAttribute('style', 'animation: only-shadow' + A);
        css(kf('only-shadow', 4), h4.shadowRoot);
        h5.shadowRoot.adoptedStyleSheets = [shared, sheet(':host { animation: adopted' + A + ' }')];
        css(':host { animation: shared-name' + A + ' } .h { animation-name: inherit; animation-duration: 100s; animation-play-state: paused }' + kf('shared-name', 3), h6.shadowRoot);
        css(':host::before { content: \"x\"; animation: shared-name' + A + ' }' + kf('shared-name', 3), h7.shadowRoot);

        var ha = host('ha'), sa = ha.shadowRoot;
        css(kf('of-a', 11) + kf('shared-name', 12) + '#hb::part(q1) { animation: shared-name' + A + ' } #hb::part(q2) { animation: of-b' + A + ' }' +
            '#hb::part(q3) { animation: only-doc' + A + ' }', sa);
        var hb = host('hb', sa), sb = hb.shadowRoot;
        css(kf('of-b', 13) + '.a { animation: of-a' + A + ' } .d { animation: only-doc' + A + ' } .m { animation: shared-name' + A + ' }', sb);
        0");
    let cases = [
        // Desde el arbol de sombra: el suyo gana y lo que no tiene se busca fuera.
        ("ml(add(s1, {class: 'a'}))", "3"),
        ("ml(add(s1, {class: 'd'}))", "1"),
        ("ml(add(s1, {class: 's'}))", "4"),
        ("ml(add(s1, {style: 'animation: shared-name' + A}))", "3"),
        ("ml(add(s1, {class: 'ad'}))", "5"),
        ("ml(add(s1, {class: 'o'}))", "7"),
        ("ml(add(s1, {class: 'b'}), '::before')", "3"),
        ("ml(add(add(s1, {class: 'p'}), {class: 'h'}))", "3"),
        // Las reglas del arbol sobre lo de fuera.
        ("ml(add(h1, {class: 'sa', slot: 'x'}))", "3"),
        ("ml(add(h1, {class: 'ss'}))", "4"),
        ("ml(h2)", "3"),
        ("ml(h3)", "4"),
        ("ml(h5)", "5"),
        ("ml(add(h6.shadowRoot, {class: 'h'}))", "3"),
        ("ml(h7, '::before')", "3"),
        // Las del documento no ven lo de dentro de una sombra, tampoco con `::part()` ni con la
        // variable que pone el anfitrion.
        ("ml(add(s1, {part: 'p1'}))", "2"),
        ("ml(add(s1, {part: 'p2'}))", "0"),
        ("ml(add(document.body, {class: 'light'}))", "0"),
        ("ml(h4)", "0"),
        ("ml(add(h1, {class: 'by-var'}))", "2"),
        // Dos niveles.
        ("ml(add(sb, {class: 'a'}))", "11"),
        ("ml(add(sb, {class: 'd'}))", "1"),
        ("ml(add(sb, {class: 'm'}))", "12"),
        ("ml(add(sb, {part: 'q1'}))", "12"),
        ("ml(add(sb, {part: 'q2'}))", "0"),
        ("ml(add(sb, {part: 'q3'}))", "1"),
    ];
    for (script, want) in cases {
        assert_eq!(t.js(script), want, "{script}");
    }
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn keyframes_that_arrive_or_change_in_a_shadow_tree_reach_the_animations() {
    let mut t = page();
    t.js("
        var h = host('h'), s = h.shadowRoot;
        css('.w { animation: late' + A + ' } :host { animation: late' + A + ' }', s);
        var w = add(s, { class: 'w' });
        var both = () => ml(w) + ' ' + ml(h);
        0");
    let steps = [
        ("both()", "0 0"),
        ("var late = css(kf('late', 14), s); both()", "14 14"),
        ("late.textContent = kf('late', 15); both()", "15 15"),
        ("late.remove(); both()", "0 0"),
        ("var a = sheet(''); s.adoptedStyleSheets = [a]; a.insertRule(kf('late', 16)); both()", "16 16"),
        ("a.cssRules[0].appendRule('from, to { margin-left: 17px }'); both()", "17 17"),
        ("a.cssRules[0].cssRules[1].style.marginLeft = '18px'; both()", "18 18"),
        ("a.deleteRule(0); both()", "0 0"),
        // Una del documento se usa mientras la sombra no tenga la suya.
        ("css(kf('late', 19), document.head); both()", "19 19"),
        ("a.replaceSync(kf('late', 20)); both()", "20 20"),
        ("a.disabled = true; both()", "19 19"),
    ];
    for (script, want) in steps {
        assert_eq!(t.js(script), want, "{script}");
    }
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn cssom_edits_of_keyframes_redo_the_running_animations() {
    let mut t = page();
    t.js("
        var style = css('.c { animation: moved' + A + ' }', document.head).sheet;
        var c = add(document.body, { class: 'c' });
        var k;
        0");
    let steps = [
        ("ml(c)", "0"),
        ("style.insertRule(kf('moved', 21), style.cssRules.length); k = style.cssRules[style.cssRules.length - 1]; ml(c)", "21"),
        ("k.appendRule('from, to { margin-left: 22px }'); ml(c)", "22"),
        ("k.cssRules[1].style.marginLeft = '23px'; ml(c)", "23"),
        ("k.deleteRule('from, to'); ml(c)", "21"),
        ("k.name = 'other'; ml(c)", "0"),
        ("k.name = 'moved'; ml(c)", "21"),
        ("style.deleteRule(style.cssRules.length - 1); ml(c)", "0"),
    ];
    for (script, want) in steps {
        assert_eq!(t.js(script), want, "{script}");
    }
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}
