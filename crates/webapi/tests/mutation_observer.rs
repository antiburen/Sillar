//! DOM: `MutationObserver`, las opciones de `observe()` y los registros transitorios.
#![forbid(unsafe_code)]

mod common;
use common::threads::*;
use common::*;

/// Un arbol `p > c > g` y un observador que anota `tipo destino`.
const TREE: &str = "var p = document.createElement('p'), c = p.appendChild(document.createElement('c')), g = c.appendChild(document.createElement('g'));
    var mo = new MutationObserver(() => {}), got = () => mo.takeRecords().map(r => r.type + ' ' + r.target.localName).join();";

#[test]
fn una_opcion_presente_enciende_su_tipo() {
    let (mut w, _) = page("https://a.example/");
    let code = r#"(() => { const t = o => { try { new MutationObserver(() => {}).observe(document, o); return 'ok'; } catch (e) { return e.name; } };
      return [t({ attributeOldValue: false }), t({ characterDataOldValue: false }), t({ attributeFilter: [] }), t({ subtree: true }),
        t({ attributes: false, attributeOldValue: true, childList: true })].join(); })()"#;
    assert_eq!(js(&mut w, code), "ok,ok,ok,TypeError,TypeError");
}

#[test]
fn lo_quitado_se_deja_de_observar_en_la_microtarea_aunque_no_haya_registro() {
    let (mut w, _) = page("https://a.example/");
    js(&mut w, TREE);
    // Quitarlo no da registro a este observador: aun asi, lo suelta al acabar la tarea.
    js(&mut w, "mo.observe(p, { attributes: true, subtree: true }); c.remove()");
    assert_eq!(js(&mut w, "c.setAttribute('a', ''); got()"), "");
}

#[test]
fn observar_otra_vez_suelta_tambien_lo_quitado_de_lo_quitado() {
    let (mut w, _) = page("https://a.example/");
    js(&mut w, TREE);
    let code = "mo.observe(p, { childList: true, subtree: true }); c.remove(); g.remove(); mo.observe(p, { childList: true, subtree: true });
      c.append('x'); g.append('y'); got()";
    assert_eq!(js(&mut w, code), "childList p,childList c");
}

#[test]
fn replace_children_con_un_hijo_propio_da_un_solo_registro() {
    let (mut w, _) = page("https://a.example/");
    js(&mut w, TREE);
    let code = "p.append('x'); mo.observe(p, { childList: true }); p.replaceChildren(c);
      mo.takeRecords().map(r => [r.removedNodes.length, r.addedNodes.length]).join(';')";
    assert_eq!(js(&mut w, code), "2,1");
}
