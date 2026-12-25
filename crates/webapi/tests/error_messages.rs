//! Los errores de la plataforma nombran el miembro que los crea, con las formas de Chrome
//! (contrastadas con Chrome 159).
#![forbid(unsafe_code)]

mod common;
use common::*;

#[test]
fn los_errores_nombran_su_miembro() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        const msg = f => { try { f() } catch (e) { eq(e.stack.split('\n')[0], e.name + ': ' + e.message); return e.message } return 'nada' };
        const el = document.createElement('div');
        eq(msg(() => el.appendChild(1)), "Failed to execute 'appendChild' on 'Node': parameter 1 is not of type 'Node'.");
        eq(msg(() => el.setAttribute('a')), "Failed to execute 'setAttribute' on 'Element': 2 arguments required, but only 1 present.");
        eq(msg(() => new Event()), "Failed to construct 'Event': 1 argument required, but only 0 present.");
        eq(msg(() => document.createTreeWalker(1)), "Failed to execute 'createTreeWalker' on 'Document': parameter 1 is not of type 'Node'.");
        eq(msg(() => document.querySelector('!')).indexOf("Failed to execute 'querySelector' on 'Document': "), 0);
        eq(msg(() => new HTMLElement()), "Failed to construct 'HTMLElement': Illegal constructor");
        eq(msg(() => new Node()), "Failed to construct 'Node': Illegal constructor");
        eq(msg(() => Node.prototype.appendChild.call({}, el)), 'Illegal invocation');
        // Lo que lanza el script al convertir un argumento llega tal cual.
        eq(msg(() => document.createTextNode('x').substringData({ valueOf() { throw new TypeError('mio') } }, 1)), 'mio');
        // Un oyente no hereda el nombre de `dispatchEvent`, y al volver de el sigue el de fuera.
        let dentro;
        el.addEventListener('x', () => { dentro = msg(() => el.appendChild(1)) + '|' + msg(() => { throw new TypeError('suyo') }) });
        el.dispatchEvent(new Event('x'));
        eq(dentro, "Failed to execute 'appendChild' on 'Node': parameter 1 is not of type 'Node'.|suyo");
        eq(msg(() => el.dispatchEvent(1)).indexOf("Failed to execute 'dispatchEvent' on 'EventTarget': "), 0);
        // El motivo de un aborto no es el fallo de `abort`.
        const c = new AbortController();
        c.abort();
        eq(c.signal.reason.message, 'signal is aborted without reason');
        "#,
    );
}

/// Lo que no se puede clonar se nombra como en Chrome, con el miembro que lo intentaba.
#[test]
fn los_errores_de_clonado_dicen_que_no_se_pudo_clonar() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        const msg = f => { try { f() } catch (e) { return e.name + ': ' + e.message } return 'nada' };
        const on = (m, t, rest) => `DataCloneError: Failed to execute '${m}' on '${t}': ${rest}`;
        const sc = rest => on('structuredClone', 'Window', rest);
        eq(msg(() => structuredClone(x => x)), sc('x => x could not be cloned.'));
        eq(msg(() => structuredClone({ a: class A {} })), sc('class A {} could not be cloned.'));
        eq(msg(() => structuredClone(Symbol('s'))), sc('Symbol(s) could not be cloned.'));
        eq(msg(() => structuredClone(new WeakMap)), sc('#<WeakMap> could not be cloned.'));
        eq(msg(() => structuredClone(Promise.resolve())), sc('#<Promise> could not be cloned.'));
        eq(msg(() => structuredClone(new Proxy({}, {}))), sc('#<Object> could not be cloned.'));
        eq(msg(() => structuredClone(document.body)), sc('HTMLBodyElement object could not be cloned.'));
        eq(msg(() => history.pushState(() => 1, '')), on('pushState', 'History', '() => 1 could not be cloned.'));
        eq(msg(() => postMessage(() => 1, '*')), on('postMessage', 'Window', '() => 1 could not be cloned.'));
        eq(msg(() => new MessageChannel().port1.postMessage(() => 1)), on('postMessage', 'MessagePort', '() => 1 could not be cloned.'));
        const ab = new ArrayBuffer(1);
        eq(msg(() => structuredClone(1, { transfer: [ab, ab] })), sc('ArrayBuffer at index 1 is a duplicate of an earlier ArrayBuffer.'));
        eq(msg(() => structuredClone(1, { transfer: [{}] })), sc('Value at index 0 does not have a transferable type.'));
        const options = "TypeError: Failed to execute 'structuredClone' on 'Window': Failed to read the 'transfer' property from 'StructuredSerializeOptions': ";
        eq(msg(() => structuredClone(1, { transfer: [1] })), options + "Failed to convert value to 'object'.");
        eq(msg(() => structuredClone(1, { transfer: 1 })), options + 'The provided value cannot be converted to a sequence.');
        eq(msg(() => postMessage(1, 'zz')), "SyntaxError: Failed to execute 'postMessage' on 'Window': Invalid target origin 'zz' in a call to 'postMessage'.");
        // Un puerto no puede irse por si mismo.
        const c = new MessageChannel();
        eq(msg(() => c.port1.postMessage(1, [c.port1])), on('postMessage', 'MessagePort', 'Port at index 0 contains the source port.'));
        "#,
    );
}
