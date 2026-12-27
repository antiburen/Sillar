//! Plantillas: copiar las anidadas muy hondas no usa la pila (regla 4), su contenido cuenta para
//! el limite de nodos y, como en Chrome, es inerte y una copia sin `deep` queda vacia.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_dom::NodeData;

/// Pone en `deep` una cadena de 200.000 plantillas, cada una en el contenido de la anterior. Se
/// monta en el arbol directamente: bajar por ella desde un guion envolveria cada nivel.
fn nest(w: &mut sillar_webapi::Window) {
    js(w, "var host = document.createElement('div'); host.id = 'h'; host.innerHTML = '<template></template>'; document.body.append(host); 0");
    {
        let mut d = w.document_mut();
        let mut cur = d.element_by_id("h").and_then(|h| d.children(h).next()).expect("la plantilla");
        let mut data = d.get(cur).expect("la plantilla").data.clone();
        if let NodeData::Element(e) = &mut data {
            e.template_contents = None;
        }
        for _ in 1..200_000 {
            let content = d.create(NodeData::DocumentFragment);
            let inner = d.create(data.clone());
            d.append(content, inner).expect("un hijo nuevo");
            d.element_mut(cur).expect("la plantilla").template_contents = Some(content);
            cur = inner;
        }
    }
    js(w, "var deep = host.firstChild; 0");
}

#[test]
fn copiar_plantillas_muy_anidadas_no_es_recursivo() {
    let (mut w, _) = window();
    nest(&mut w);
    let whole = (200_000 * "<template></template>".len()).to_string();
    assert_eq!(js(&mut w, "deep.outerHTML.length"), whole);
    assert_eq!(
        js(
            &mut w,
            "var c = deep.cloneNode(true); [c.outerHTML.length, c.isEqualNode(deep), new XMLSerializer().serializeToString(c).length > c.outerHTML.length].join()"
        ),
        format!("{whole},true,true")
    );
    assert_eq!(js(&mut w, "c = null; document.importNode(deep, true).outerHTML.length"), whole);
    w.collect_garbage();
    // A otra ventana y de vuelta.
    assert_eq!(
        js(
            &mut w,
            "var f = document.createElement('iframe'); document.body.append(f); var there = f.contentDocument.importNode(deep, true); there.outerHTML.length"
        ),
        whole
    );
    w.collect_garbage();
    assert_eq!(js(&mut w, "var back = document.importNode(there, true); back.outerHTML.length"), whole);
    // El contenido de las plantillas cuenta: se para antes de pasar del limite de nodos.
    js(&mut w, "back = there = null;");
    w.collect_garbage();
    assert_eq!(
        js(&mut w, "var keep = [], error = ''; try { for (let i = 0; i < 8; i++) keep.push(deep.cloneNode(true)); } catch (e) { error = e.name; } error"),
        "QuotaExceededError"
    );
    assert!(w.document().len() <= 1 << 21, "{}", w.document().len());
    js(&mut w, "host.remove(); host = keep = deep = null;");
    w.collect_garbage();
    assert!(w.document().len() < 1000, "{}", w.document().len());
}

#[test]
fn el_contenido_copiado_es_inerte_y_sin_deep_no_se_copia() {
    let (mut w, _) = window();
    js(
        &mut w,
        "var n = 0; customElements.define('x-c', class extends HTMLElement { constructor() { super(); n++; } }); \
         var t = document.createElement('template'); t.innerHTML = '<x-c></x-c><template><x-c></x-c><p></p></template>'; \
         var run = f => { n = 0; const r = f(); return n + ':' + r; };",
    );
    let inner = "<x-c></x-c><template><x-c></x-c><p></p></template>";
    assert_eq!(js(&mut w, "run(() => t.cloneNode(true).innerHTML)"), format!("0:{inner}"));
    assert_eq!(js(&mut w, "run(() => document.importNode(t, true).innerHTML)"), format!("0:{inner}"));
    assert_eq!(js(&mut w, "run(() => { const c = t.cloneNode(false); return c.content.childNodes.length + c.outerHTML; })"), "0:0<template></template>");
    assert_eq!(js(&mut w, "run(() => document.importNode(t, false).content.childNodes.length)"), "0:0");
    assert_eq!(js(&mut w, "run(() => document.importNode(t.content, true).childNodes.length)"), "1:2");
    assert_eq!(js(&mut w, "run(() => t.content.cloneNode(true).childNodes.length)"), "0:2");
}
