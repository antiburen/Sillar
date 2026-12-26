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
