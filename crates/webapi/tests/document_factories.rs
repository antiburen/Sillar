//! DOM: los documentos y los nodos que crea el script (`DOMImplementation`, `new Document()`) y los
//! nombres que admiten.
#![forbid(unsafe_code)]

mod common;
use common::threads::*;
use common::*;

/// `f()` da el nombre de la excepcion, o `ok`.
const TRY: &str = "const t = f => { try { f(); return 'ok'; } catch (e) { return e.name; } };";

#[test]
fn lo_creado_es_del_documento_que_lo_crea() {
    let (mut w, _) = page("https://a.example/");
    let code = r#"(() => { const o = document.implementation.createHTMLDocument(), dt = o.implementation.createDocumentType('a', '', '');
      return [dt.ownerDocument === o, document.implementation.createDocumentType('a', '', '').ownerDocument === document].join(); })()"#;
    assert_eq!(js(&mut w, code), "true,true");
}

#[test]
fn documentos_nuevos() {
    let (mut w, _) = page("https://a.example/");
    let code = r#"(() => { const d = new Document(), x = document.implementation.createDocument(undefined, 'r', null);
      return [Object.getPrototypeOf(d) === Document.prototype, d.characterSet, d.createElement('A').localName, x instanceof XMLDocument,
        x.documentElement.namespaceURI, x.charset, document.implementation.createHTMLDocument().inputEncoding].join(); })()"#;
    assert_eq!(js(&mut w, code), "true,UTF-8,A,true,,UTF-8,UTF-8");
}

#[test]
fn create_document_comprueba_antes_de_mover_el_tipo() {
    let (mut w, _) = page("https://a.example/");
    let code = format!(
        r#"(() => {{ {TRY} const i = document.implementation, dt = i.createDocumentType('a', '', ''), first = i.createDocument(null, '', dt);
      return [t(() => i.createDocument(null, '1x', dt)), dt.ownerDocument === first, t(() => i.createDocument(null, 'r', document.body)),
        document.body !== null, i.createDocument(null, 'r', dt).firstChild === dt].join(); }})()"#
    );
    assert_eq!(js(&mut w, &code), "InvalidCharacterError,true,TypeError,true,true");
}

#[test]
fn nombres() {
    let (mut w, _) = page("https://a.example/");
    let code = format!(
        r#"(() => {{ {TRY} const ns = 'urn:x';
      return [t(() => document.createElementNS(ns, 'f:o:o')), t(() => document.createElementNS(null, 'f:o:o')), t(() => document.createElementNS(ns, 'a:0')),
        t(() => document.createElement(':a<')), t(() => document.createElement('_a-1.b')), t(() => document.createElementNS(ns, 'p=q:a')),
        t(() => document.createProcessingInstruction('a?', '')), t(() => document.createProcessingInstruction('a\u00b7-1', ''))].join(); }})()"#
    );
    assert_eq!(js(&mut w, &code), "ok,NamespaceError,InvalidCharacterError,InvalidCharacterError,ok,ok,InvalidCharacterError,ok");
}

#[test]
fn undefined_es_null_donde_se_admite_null() {
    let (mut w, _) = page("https://a.example/");
    let code = r#"(() => { const e = document.createElementNS(undefined, 'a'), p = document.createElement('p'); p.textContent = 'x'; p.textContent = undefined;
      return [e.namespaceURI, p.textContent.length].join(); })()"#;
    assert_eq!(js(&mut w, code), ",0");
}
