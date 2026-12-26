//! El analisis de un fragmento mejora los elementos personalizados aunque queden sueltos, como en
//! Chrome, pero no en plantillas ni en documentos sin ventana.
#![forbid(unsafe_code)]

mod common;
use common::*;

const PAGE: &str = "<!DOCTYPE html><meta charset=utf-8><body><script>
var log = [];
const take = () => log.splice(0).join('; ');
customElements.define('x-y', class extends HTMLElement {
    static observedAttributes = ['a'];
    constructor() { super(); log.push('ctor ' + this.id + (this.parentNode ? ' p' : ' np') + ' kids=' + this.childNodes.length + ' next=' + (this.nextSibling ? 'y' : 'n')); }
    connectedCallback() { log.push('conn ' + this.id); }
    attributeChangedCallback(n, o, v) { log.push('attr ' + this.id + ' ' + v); }
});
customElements.define('b-i', class extends HTMLButtonElement { constructor() { super(); log.push('builtin'); } }, { extends: 'button' });
var d = () => document.createElement('div');
</script>";

fn page() -> Test {
    let mut t = Test::scripted();
    t.load(PAGE);
    t
}

#[test]
fn a_loose_element_upgrades_what_is_parsed_into_it() {
    let mut t = page();
    assert_eq!(
        t.js("var e = d(); e.innerHTML = '<x-y id=a a=1><span></span></x-y><x-y id=b></x-y>'; log.push('after ' + e.firstChild.matches(':defined')); take()"),
        "ctor a p kids=1 next=y; attr a 1; ctor b p kids=0 next=n; after true"
    );
    assert_eq!(t.js("d().innerHTML = '<button is=b-i></button>'; take()"), "builtin");
    assert_eq!(t.js("e = d(); e.innerHTML = '<p></p>'; e.firstChild.outerHTML = '<x-y id=o></x-y>'; take()"), "ctor o p kids=0 next=n");
    assert_eq!(t.js("d().insertAdjacentHTML('beforeend', '<x-y id=j></x-y>'); take()"), "ctor j p kids=0 next=n");
    assert_eq!(t.js("var w = d(); e = d(); w.append(e); e.insertAdjacentHTML('afterend', '<x-y id=k></x-y>'); take()"), "ctor k p kids=0 next=n");
    assert_eq!(t.js("document.createRange().createContextualFragment('<x-y id=cf></x-y>'); log.push('after'); take()"), "ctor cf p kids=0 next=n; after");
    assert_eq!(t.js("d().attachShadow({ mode: 'open' }).innerHTML = '<x-y id=sh></x-y>'; take()"), "ctor sh p kids=0 next=n");
    assert_eq!(t.js("d().setHTMLUnsafe('<x-y id=u></x-y>'); take()"), "ctor u p kids=0 next=n");
    assert_eq!(t.js("e = d(); e.innerHTML = '<x-y id=ti></x-y>'; document.body.append(e); take()"), "ctor ti p kids=0 next=n; conn ti");
}

#[test]
fn set_html_upgrades_only_what_it_keeps() {
    let mut t = page();
    assert_eq!(t.js("d().setHTML('<x-y id=s></x-y><p></p>', { sanitizer: {} }); take()"), "ctor s p kids=0 next=y");
    assert_eq!(t.js("d().setHTML('<x-y id=r></x-y>', { sanitizer: { removeElements: ['x-y'] } }); take()"), "");
    assert_eq!(t.js("d().setHTML('<div><x-y id=w></x-y></div>', { sanitizer: { replaceWithChildrenElements: ['div'] } }); take()"), "ctor w p kids=0 next=n");
}

#[test]
fn nothing_is_upgraded_in_a_template_or_a_document_without_a_window() {
    let mut t = page();
    for js in [
        "document.createElement('template').innerHTML = '<x-y></x-y>'",
        "var tp = document.createElement('template'), e = d(); tp.content.append(e); e.innerHTML = '<x-y></x-y>'",
        "tp = document.createElement('template'); tp.innerHTML = '<div></div>'; tp.content.firstChild.insertAdjacentHTML('beforeend', '<x-y></x-y>')",
        "document.implementation.createHTMLDocument('').body.innerHTML = '<x-y></x-y>'",
        "document.implementation.createHTMLDocument('').createElement('div').innerHTML = '<x-y></x-y>'",
        "new DOMParser().parseFromString('<x-y></x-y>', 'text/html')",
        "Document.parseHTMLUnsafe('<x-y></x-y>')",
        "Document.parseHTML('<x-y></x-y>', { sanitizer: {} })",
    ] {
        assert_eq!(t.js(&format!("{js}; take()")), "", "{js}");
    }
}

/// El constructor corre cuando el fragmento ya esta entregado, como en Chrome y Firefox: un `<script>` hermano que
/// lleve al documento se ejecuta.
#[test]
fn a_constructor_can_run_the_scripts_of_the_fragment_that_upgrades_it() {
    let mut t = page();
    t.js("var mode = ''; customElements.define('x-s', class extends HTMLElement { constructor() { super(); if (mode === 'sibling') document.body.append(this.nextSibling); if (mode === 'all') document.body.append(this.parentNode); } })");
    for (mode, left) in [("sibling", "1"), ("all", "0")] {
        let js = format!(
            "mode = '{mode}'; f = document.createRange().createContextualFragment('<x-s></x-s><script>log.push(\"ran\")<\\/script>'); log.push(f.nodeName, f.childNodes.length); take()"
        );
        assert_eq!(t.js(&format!("var f; {js}")), format!("ran; #document-fragment; {left}"), "{mode}");
    }
}
