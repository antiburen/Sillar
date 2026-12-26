//! Nodos de una ventana que llegan a metodos de otra.

use crate::common::*;

#[test]
fn las_inserciones_adoptan_y_las_comparaciones_cruzan_documentos() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        window.f = document.createElement('iframe'); document.body.appendChild(f);
        const cw = f.contentWindow;
        for (const [aqui, alli] of [[window, cw], [cw, window]]) {
            const d = aqui.document, ajeno = alli.document;
            const caja = d.createElement('div'); d.body.appendChild(caja);
            const igual = ajeno.createElement('div'); ajeno.body.appendChild(igual);
            const p = ajeno.createElement('p'); p.innerHTML = 'x<b>y</b>';
            // Sin donde ponerlo, o con un sitio que no existe, el ajeno no se mueve.
            eq(d.createElement('i').insertAdjacentElement('beforebegin', p), null);
            throws(() => caja.insertAdjacentElement('en medio', p), 'SyntaxError');
            throws(() => caja.insertAdjacentElement('beforeend', ajeno.createTextNode('t')), 'TypeError');
            eq(p.ownerDocument, ajeno);
            eq(caja.insertAdjacentElement('beforeend', p), p);
            assert(p.ownerDocument === d && p.parentNode === caja, 'adoptado');
            const tabla = d.createElement('table');
            const titulo = ajeno.createElement('caption');
            throws(() => { tabla.tHead = titulo; }, 'HierarchyRequestError');
            eq(titulo.ownerDocument, ajeno);
            tabla.caption = titulo;
            eq(tabla.caption, titulo);
            const at = ajeno.createAttribute('data-a'); at.value = '1';
            const puesto = d.createElement('p');
            eq(puesto.setAttributeNode(at), null);
            assert(puesto.getAttributeNode('data-a') === at && at.ownerElement === puesto, 'el mismo atributo');
            const usado = ajeno.createElement('p'); usado.setAttribute('x', '2');
            throws(() => puesto.setAttributeNode(usado.getAttributeNode('x')), 'InUseAttributeError');
            const uno = caja.compareDocumentPosition(igual), otro = igual.compareDocumentPosition(caja);
            eq(uno & 33, 33);
            eq((uno & 6) + (otro & 6), 6);
            caja.replaceChildren();
            assert(caja.isEqualNode(igual), 'iguales entre documentos');
            igual.textContent = 'z';
            assert(!caja.isEqualNode(igual), 'distintos');
        }
        "#,
    );
    check(&mut w, "window.g = document.createElement('iframe'); document.body.prepend(g); g.contentDocument.body;");
    assert!(w.lend_foreign_body_for_tests("ajeno"));
    check(
        &mut w,
        r#"
        const caja = document.createElement('div'); document.body.appendChild(caja);
        throws(() => caja.insertAdjacentElement('beforeend', ajeno), 'TypeError');
        throws(() => caja.compareDocumentPosition(ajeno), 'TypeError');
        throws(() => caja.isEqualNode(ajeno), 'TypeError');
        throws(() => { document.createElement('table').caption = ajeno; }, 'TypeError');
        "#,
    );
}

#[test]
fn la_seleccion_no_toma_nodos_de_otro_documento() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        window.f = document.createElement('iframe'); document.body.appendChild(f);
        const cw = f.contentWindow;
        for (const [aqui, alli] of [[window, cw], [cw, window]]) {
            const d = aqui.document, a = d.createElement('div'), p = alli.document.createElement('p');
            a.textContent = 'uno'; d.body.appendChild(a);
            p.textContent = 'dos'; alli.document.body.appendChild(p);
            const s = aqui.getSelection(), igual = () => { eq(s.rangeCount, 1); eq(s.anchorNode, a); eq(s.anchorOffset, 1); };
            s.removeAllRanges(); s.collapse(a, 1);
            s.collapse(p, 1); igual();
            s.setPosition(p, 1); igual();
            s.extend(p, 1); igual();
            s.selectAllChildren(p); igual();
            s.setBaseAndExtent(a, 0, p, 1); igual();
            s.setBaseAndExtent(p, 0, a, 1); igual();
            const r = alli.document.createRange(); r.selectNodeContents(p);
            s.removeAllRanges(); s.addRange(r); eq(s.rangeCount, 0);
            s.selectAllChildren(d.body);
            eq(s.containsNode(p, true), false);
            // Un desplazamiento que se pasa falla igual.
            throws(() => s.collapse(p, 99), 'IndexSizeError');
            s.collapse(a, 1);
            // `extend` mira antes el documento.
            s.extend(p, 99); igual();
            throws(() => s.setBaseAndExtent(a, 99, p, 0), 'IndexSizeError');
            throws(() => s.setBaseAndExtent(a, 0, p, 99), 'IndexSizeError');
            const hoja = new alli.CSSStyleSheet();
            throws(() => { d.adoptedStyleSheets = [hoja]; }, 'NotAllowedError');
            // `upgrade` mejora con el registro del documento del nodo.
            const suelto = alli.document.createElement('mi-suelto');
            class Suelto extends alli.HTMLElement {}
            alli.customElements.define('mi-suelto', Suelto);
            assert(!(suelto instanceof Suelto), 'aun sin mejorar');
            aqui.customElements.upgrade(suelto);
            assert(suelto instanceof Suelto, 'con el registro de su documento');
            a.remove(); p.remove();
        }
        throws(() => getSelection().collapse(cw, 0), 'TypeError');
        "#,
    );
    check(&mut w, "window.g = document.createElement('iframe'); document.body.prepend(g); g.contentDocument.body;");
    assert!(w.lend_foreign_body_for_tests("ajeno"));
    check(
        &mut w,
        r#"
        const s = getSelection();
        throws(() => s.collapse(ajeno, 0), 'TypeError');
        throws(() => s.selectAllChildren(ajeno), 'TypeError');
        throws(() => s.containsNode(ajeno), 'TypeError');
        throws(() => customElements.upgrade(ajeno), 'TypeError');
        "#,
    );
}

#[test]
fn import_node_copia_de_otra_ventana() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        window.f = document.createElement('iframe'); document.body.appendChild(f);
        const cw = f.contentWindow;
        for (const [aqui, alli] of [[window, cw], [cw, window]]) {
            const d = aqui.document, ajeno = alli.document;
            const p = ajeno.createElement('p');
            p.innerHTML = 'x<input><template><b>t</b></template><!--c-->';
            p.firstElementChild.value = 'escrito';
            ajeno.body.appendChild(p);
            const c = d.importNode(p, true);
            assert(c !== p && c.ownerDocument === d && c.parentNode === null && c instanceof aqui.HTMLElement, 'una copia de aqui');
            eq(p.parentNode, ajeno.body);
            eq(c.outerHTML, p.outerHTML);
            eq(c.querySelector('input').value, 'escrito');
            const t = c.querySelector('template');
            eq(t.content.firstChild.textContent, 't');
            assert(t.content.ownerDocument !== ajeno, 'el contenido tambien se copia');
            eq(d.importNode(p).childNodes.length, 0);
            eq(d.importNode(ajeno.createTextNode('s')).nodeValue, 's');
            throws(() => d.importNode(ajeno), 'NotSupportedError');
            throws(() => d.importNode(p.attachShadow({ mode: 'open' }) && p.shadowRoot), 'NotSupportedError');
            class Mio extends aqui.HTMLElement { constructor() { super(); this.hecho = true; } }
            aqui.customElements.define('mi-copia', Mio);
            const mio = ajeno.createElement('mi-copia');
            assert(d.importNode(mio) instanceof Mio, 'se mejora en la ventana que copia');
            assert(!(mio instanceof Mio), 'el original no');
            const inerte = d.implementation.createHTMLDocument('');
            const quieto = inerte.importNode(mio);
            eq(quieto.ownerDocument, inerte);
            eq(quieto.hecho, undefined);
            p.remove();
        }
        "#,
    );
    check(&mut w, "window.g = document.createElement('iframe'); document.body.prepend(g); g.contentDocument.body;");
    assert!(w.lend_foreign_body_for_tests("ajeno"));
    check(&mut w, "throws(() => document.importNode(ajeno, true), 'TypeError');");
}
