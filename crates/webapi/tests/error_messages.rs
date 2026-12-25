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
