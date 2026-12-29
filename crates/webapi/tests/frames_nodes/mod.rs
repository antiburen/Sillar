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

#[test]
fn un_range_se_muda_a_la_ventana_de_sus_extremos() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        window.f = document.createElement('iframe'); document.body.appendChild(f);
        const cw = f.contentWindow;
        for (const [aqui, alli] of [[window, cw], [cw, window]]) {
            const d = aqui.document, ajeno = alli.document;
            const a = d.createElement('div'); a.innerHTML = 'uno<b>dos</b>tres'; d.body.appendChild(a);
            const p = ajeno.createElement('p'); p.innerHTML = 'alfa<i>beta</i>gamma'; ajeno.body.appendChild(p);
            const sel = aqui.getSelection();
            const r = d.createRange(); r.selectNodeContents(a);
            sel.removeAllRanges(); sel.addRange(r); eq(sel.rangeCount, 1);
            // Se muda: es el mismo objeto, con su interfaz, y deja de ser el de la seleccion.
            r.setStart(p, 1);
            eq(sel.rangeCount, 0);
            eq(sel.anchorNode, null);
            assert(r.startContainer === p && r.endContainer === p, 'recogido en el punto');
            eq(r.startOffset, 1); eq(r.endOffset, 1);
            assert(r instanceof aqui.Range, 'la interfaz no cambia');
            sel.addRange(r); eq(sel.rangeCount, 0);
            alli.getSelection().addRange(r); eq(alli.getSelection().rangeCount, 1);
            alli.getSelection().removeAllRanges();
            // Lo que cambia donde esta lo mueve; lo que cambia donde estaba, no.
            r.setEnd(p, 3);
            p.insertBefore(ajeno.createElement('u'), p.firstChild);
            eq(r.startOffset, 2); eq(r.endOffset, 4);
            a.insertBefore(d.createElement('u'), a.firstChild);
            a.replaceChildren('uno', d.createElement('b'), 'tres');
            eq(r.startContainer, p); eq(r.startOffset, 2); eq(r.endOffset, 4);
            eq(r.toString(), 'betagamma');
            eq(r.commonAncestorContainer, p);
            assert(r.cloneRange().startContainer === p, 'se copia donde esta');
            // Cada manera de poner un extremo lo lleva.
            r.setEnd(a, 2);
            assert(r.startContainer === a && r.endContainer === a, 'setEnd recoge sobre el final');
            eq(r.startOffset, 2);
            r.setStartBefore(p); eq(r.startContainer, ajeno.body); eq(r.endContainer, ajeno.body);
            r.setEndAfter(a); eq(r.startContainer, d.body);
            r.setStartAfter(p); eq(r.startContainer, ajeno.body);
            r.setEndBefore(a); eq(r.endContainer, d.body);
            r.selectNode(p); eq(r.startContainer, ajeno.body); eq(r.endOffset - r.startOffset, 1);
            r.selectNodeContents(a); eq(r.startContainer, a); eq(r.toString(), 'unotres');
            // Como en la norma, lo que falla no lo toca.
            throws(() => r.setStart(p, 99), 'IndexSizeError');
            throws(() => r.setEnd(p, 99), 'IndexSizeError');
            const suelto = ajeno.createElement('i');
            throws(() => r.selectNode(suelto), 'InvalidNodeTypeError');
            throws(() => r.setStartBefore(suelto), 'InvalidNodeTypeError');
            throws(() => r.selectNodeContents(ajeno.implementation.createDocumentType('a', '', '')), 'InvalidNodeTypeError');
            eq(r.startContainer, a); eq(r.toString(), 'unotres');
            a.remove(); p.remove();
        }
        "#,
    );
}

#[test]
fn comparar_no_muda_un_range_e_insertar_adopta() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        window.f = document.createElement('iframe'); document.body.appendChild(f);
        const cw = f.contentWindow;
        for (const [aqui, alli] of [[window, cw], [cw, window]]) {
            const d = aqui.document, ajeno = alli.document;
            const a = d.createElement('div'); a.textContent = 'uno'; d.body.appendChild(a);
            const p = ajeno.createElement('p'); p.textContent = 'dos'; ajeno.body.appendChild(p);
            const r = d.createRange(); r.selectNodeContents(a);
            throws(() => r.comparePoint(p, 0), 'WrongDocumentError');
            eq(r.isPointInRange(p, 0), false);
            eq(r.intersectsNode(p), false);
            const suyo = ajeno.createRange(); suyo.selectNodeContents(p);
            throws(() => r.compareBoundaryPoints(0, suyo), 'WrongDocumentError');
            throws(() => r.compareBoundaryPoints(7, suyo), 'NotSupportedError');
            eq(r.startContainer, a);
            const em = ajeno.createElement('em');
            r.insertNode(em);
            assert(em.ownerDocument === d && a.firstChild === em, 'adoptado');
            const caja = ajeno.createElement('s');
            r.selectNodeContents(a.lastChild);
            r.surroundContents(caja);
            assert(caja.ownerDocument === d && caja.parentNode === a && caja.textContent === 'uno', 'envuelto');
            // Si no se puede poner, el ajeno se queda donde esta.
            const texto = d.createRange(); texto.setStart(d.createTextNode('x'), 0);
            const quieto = ajeno.createElement('q');
            throws(() => texto.insertNode(quieto), 'HierarchyRequestError');
            eq(quieto.ownerDocument, ajeno);
            a.remove(); p.remove();
        }
        "#,
    );
    check(&mut w, "window.g = document.createElement('iframe'); document.body.prepend(g); g.contentDocument.body;");
    assert!(w.lend_foreign_body_for_tests("ajeno"));
    check(
        &mut w,
        r#"
        const r = document.createRange(); r.selectNodeContents(document.body);
        for (const m of ['setStart', 'setEnd', 'comparePoint', 'isPointInRange']) throws(() => r[m](ajeno, 0), 'TypeError');
        for (const m of ['setStartBefore', 'setStartAfter', 'setEndBefore', 'setEndAfter', 'selectNode', 'selectNodeContents',
            'intersectsNode', 'insertNode', 'surroundContents']) throws(() => r[m](ajeno), 'TypeError');
        eq(r.startContainer, document.body);
        throws(() => r.setStart.call(g.contentWindow, document.body, 0), 'TypeError');
        "#,
    );
}

#[test]
fn un_range_en_un_marco_que_se_quita_a_medias() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        const f = document.createElement('iframe'); document.body.appendChild(f);
        const cd = f.contentDocument;
        const p = cd.createElement('p'); p.textContent = 'alfa'; cd.body.appendChild(p);
        const a = document.createElement('div'); a.textContent = 'uno'; document.body.appendChild(a);
        const r = document.createRange(); r.selectNodeContents(p);
        const otro = document.createRange(); otro.selectNodeContents(a);
        f.remove();
        p.appendChild(cd.createTextNode('!'));
        // El que se mudo se quedo con la ventana que ya no esta: no se cae nada ni se confunde con
        // otro objeto de la pagina, y los de la pagina siguen como estaban.
        for (const usa of [() => r.toString(), () => r.selectNodeContents(a), () => r.startContainer]) {
            try { const x = usa(); assert(x === undefined || x === p || x === 'alfa', 'lo suyo: ' + x); } catch (e) { eq(e.name, 'TypeError'); }
        }
        eq(otro.toString(), 'uno');
        otro.setEnd(a.firstChild, 2);
        eq(otro.toString(), 'un');
        // Ya no hay a donde mudarse.
        throws(() => otro.setStart(p, 0), 'TypeError');
        eq(otro.toString(), 'un');
        "#,
    );
}

#[test]
fn un_observador_vigila_nodos_de_otro_documento() {
    let (mut w, _) = window();
    check(
        &mut w,
        "window.f = document.createElement('iframe'); document.body.appendChild(f);
         window.g = document.createElement('iframe'); document.body.appendChild(g); window.log = [];",
    );
    for pair in ["window, f.contentWindow", "f.contentWindow, window", "f.contentWindow, g.contentWindow"] {
        let round = r#"
            const [aqui, alli] = [PAREJA], d = aqui.document, e = window.e = alli.document;
            const todo = {childList: true, subtree: true, attributes: true};
            const mo = window.mo = new aqui.MutationObserver(function (r, o) { log.push(r.map(x => x.type[0] + x.target.nodeName).join() + (this === mo && o === mo)); });
            // El documento entero y un nodo suyo; lo de aqui y lo de alli, en una sola cola y en orden.
            mo.observe(e, todo); mo.observe(e.body, {childList: true}); mo.observe(d.body, todo);
            const p = window.p = e.createElement('p');
            e.body.append(p); d.body.title = 't'; p.id = 'x';
            const r = mo.takeRecords();
            eq(r.map(x => x.type + ' ' + x.target.nodeName).join(), 'childList BODY,attributes BODY,attributes P');
            assert(r[0].addedNodes[0] === p && r[0].target === e.body && r[2].target === p, 'nodos');
            eq(mo.takeRecords().length, 0);
            // Lo que sale del arbol se sigue viendo hasta el aviso.
            p.remove(); p.id = 'y'; d.body.title = '';
        "#;
        check(&mut w, &round.replace("PAREJA", pair));
        check(&mut w, "eq(log.splice(0).join(' '), 'cBODY,aP,aBODYtrue'); p.id = 'z'; e.body.lang = 'es'; mo.disconnect(); e.body.lang = 'en';");
        check(&mut w, "eq(log.length, 0); mo.observe(e, {attributes: true, subtree: true}); e.body.lang = 'fr';");
        check(&mut w, "eq(log.splice(0).join(), 'aBODYtrue'); mo.disconnect();");
    }
    // Con su marco fuera, ni avisa ni molesta.
    check(
        &mut w,
        "const d = f.contentDocument, mo = new MutationObserver(() => log.push('no')); mo.observe(d, {attributes: true, subtree: true});
         f.remove(); d.body.lang = 'it'; mo.disconnect(); throws(() => mo.observe({}, {childList: true}), 'TypeError');",
    );
    // Los de otro origen no se pueden observar.
    check(&mut w, "eq(log.length, 0); window.h = document.createElement('iframe'); document.body.prepend(h); h.contentDocument.body;");
    assert!(w.lend_foreign_body_for_tests("ajeno"));
    check(&mut w, "throws(() => new MutationObserver(() => {}).observe(ajeno, {childList: true}), 'TypeError');");
}

fn con_marco() -> (sillar_webapi::Window, std::rc::Rc<Shared>) {
    let (mut w, sh) = window();
    sh.canvas.set(true);
    for (id, ancho) in [("aqui", 10.0), ("alli", 30.0)] {
        sh.rects.borrow_mut().push((id.into(), sillar_webapi::Rect { x: 1.0, y: 2.0, width: ancho, height: 5.0 }));
    }
    check(
        &mut w,
        r#"
        const f = document.createElement('iframe'); document.body.appendChild(f);
        window.cw = f.contentWindow;
        const pon = (d, id) => { const e = d.createElement('div'); e.id = id; d.body.appendChild(e); return e; };
        window.aqui = pon(document, 'aqui'); window.alli = pon(cw.document, 'alli');
        "#,
    );
    (w, sh)
}

#[test]
fn los_observadores_miran_elementos_de_otro_documento_del_mismo_origen() {
    // Aqui solo el reparto: el anfitrion de pruebas no da geometria a los documentos en blanco (la
    // prueba con medidas esta en `sillar-engine`).
    let (mut w, _sh) = con_marco();
    check(
        &mut w,
        r#"
        window.log = [];
        const nota = (que, es, o, clase) => {
            for (const e of es) assert(e instanceof clase, que + ' clase');
            log.push(que + ':' + es.map(e => e.target.id).join(','));
        };
        for (const [mio, otro, win, nombre] of [[aqui, alli, window, 'fuera'], [alli, aqui, cw, 'dentro']]) {
            const r = new win.ResizeObserver((es, o) => { assert(o === r, 'observador'); nota(nombre + ' ro', es, o, win.ResizeObserverEntry); });
            r.observe(otro); r.observe(mio);
            const i = new win.IntersectionObserver((es, o) => { assert(o === i, 'observador'); nota(nombre + ' io', es, o, win.IntersectionObserverEntry); });
            i.observe(otro);
            const quitado = new win.ResizeObserver(() => log.push(nombre + ' unobserve'));
            quitado.observe(otro); quitado.unobserve(otro);
            const suelto = new win.IntersectionObserver(() => log.push(nombre + ' disconnect'));
            suelto.observe(otro); suelto.disconnect();
        }
        // La raiz de otro documento vale y no corta nada de este; la del mismo que el objetivo, si.
        new IntersectionObserver(es => log.push('raiz ajena:' + es[0].isIntersecting + ' ' + es[0].rootBounds.width), { root: cw.document }).observe(aqui);
        new IntersectionObserver(es => log.push('raiz de alli:' + es[0].isIntersecting), { root: cw.document.body }).observe(alli);
        new IntersectionObserver(es => log.push('raiz de aqui:' + es[0].isIntersecting), { root: document }).observe(alli);
        "#,
    );
    w.run_resize_observers();
    w.run_intersection_observers();
    check(
        &mut w,
        r#"
        const esperado = ['dentro io:aqui', 'dentro ro:alli', 'dentro ro:aqui', 'fuera io:alli', 'fuera ro:alli', 'fuera ro:aqui',
            'raiz ajena:false 0', 'raiz de alli:false', 'raiz de aqui:false'];
        eq(log.slice().sort().join(' | '), esperado.join(' | '));
        "#,
    );
}

#[test]
fn lo_que_recibe_un_elemento_acepta_el_de_otro_documento_del_mismo_origen() {
    let (mut w, _sh) = con_marco();
    check(
        &mut w,
        r#"
        for (const C of [FocusEvent, MouseEvent, PointerEvent, DragEvent])
            for (const r of [alli, cw, cw.document]) assert(new C('x', { relatedTarget: r }).relatedTarget === r, C.name);
        const lienzo = cw.document.createElement('canvas'); lienzo.width = lienzo.height = 2;
        const mio = document.createElement('canvas').getContext('2d');
        assert(mio.createPattern(lienzo, 'repeat') !== null, 'patron');
        mio.drawImage(lienzo, 0, 0);
        for (const C of [ToggleEvent, CommandEvent]) assert(new C('x', { source: alli }).source === alli, C.name);
        const boton = document.createElement('button'); boton.popoverTargetElement = alli; eq(boton.popoverTargetElement, null);
        eq(new KeyframeEffect(alli, null).target, alli);
        const e = new KeyframeEffect(null, null); e.target = alli; eq(e.target, alli);
        const a = Element.prototype.animate.call(alli, { marginLeft: ['4px', '4px'] }, 1000);
        eq(a.effect.target, alli);
        eq(document.getAnimations().length, 0);
        "#,
    );
    w.run_tasks(100);
}

#[test]
fn nada_de_otro_origen_se_acepta() {
    let (mut w, _sh) = con_marco();
    assert!(w.lend_foreign_body_for_tests("ajeno"));
    check(
        &mut w,
        r#"
        const ro = new ResizeObserver(() => {}), io = new IntersectionObserver(() => {});
        throws(() => ro.observe(ajeno), 'TypeError');
        throws(() => io.observe(ajeno), 'TypeError');
        throws(() => new IntersectionObserver(() => {}, { root: ajeno }), 'TypeError');
        throws(() => new KeyframeEffect(ajeno, null), 'TypeError');
        throws(() => Element.prototype.animate.call(ajeno, null), 'TypeError');
        throws(() => new FocusEvent('x', { relatedTarget: ajeno }), 'TypeError');
        throws(() => new MouseEvent('x', { relatedTarget: ajeno }), 'TypeError');
        throws(() => new ToggleEvent('x', { source: ajeno }), 'TypeError');
        throws(() => new CommandEvent('x', { source: ajeno }), 'TypeError');
        throws(() => { document.createElement('button').popoverTargetElement = ajeno; }, 'TypeError');
        throws(() => ro.unobserve(ajeno), 'TypeError');
        const g = document.createElement('canvas').getContext('2d');
        throws(() => g.drawImage(ajeno, 0, 0), 'TypeError');
        throws(() => g.createPattern(ajeno, 'repeat'), 'TypeError');
        "#,
    );
}

#[test]
fn quitar_el_marco_deja_de_observar_sin_errores() {
    let (mut w, _sh) = con_marco();
    check(
        &mut w,
        r#"
        window.log = [];
        // Uno de dentro mira lo de fuera, y uno de fuera lo de dentro; despues el marco se va.
        for (const C of [cw.ResizeObserver, cw.IntersectionObserver]) new C(() => log.push('dentro')).observe(aqui);
        window.ro = new ResizeObserver(() => log.push('fuera ro'));
        window.io = new IntersectionObserver(() => log.push('fuera io'));
        ro.observe(alli); io.observe(alli);
        document.querySelector('iframe').remove();
        "#,
    );
    w.run_resize_observers();
    w.run_intersection_observers();
    check(&mut w, "eq(log.join(), ''); ro.unobserve(aqui); ro.disconnect(); io.disconnect();");
}
