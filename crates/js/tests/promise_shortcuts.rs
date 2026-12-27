//! Lo que `async` y los combinadores de promesas no llegan a crear: nada de ello se puede ver.
#![forbid(unsafe_code)]

mod common;
use common::{ev_in, runtime};

/// Ejecuta `src`, que apunta en `log`, con sus microtareas, y devuelve lo apuntado y los rechazos
/// que quedan sin atender.
fn trace(src: &str) -> (String, usize) {
    let mut rt = runtime();
    let prelude = "var log = []; var L = x => log.push(x); \
        var site = () => new Error().stack.split('\\n').slice(2).map(l => l.trim().replace(/ \\([^()]*:\\d+:\\d+\\)$/, '')).filter(l => !/^at t\\.js/.test(l)).join(' ');";
    rt.eval(prelude, "p.js").unwrap();
    rt.eval(src, "t.js").unwrap();
    rt.run_microtasks().unwrap();
    let rejected = rt.take_unhandled_rejections().len();
    (ev_in(&mut rt, "log.join(' | ')"), rejected)
}

/// Una funcion `async` no tiene corrutina hasta su primer `await`.
#[test]
fn una_async_que_no_espera_hace_lo_mismo_que_con_corrutina() {
    let got = trace(
        "const tick = n => { let p = Promise.resolve(); for (let i = 0; i < n; i++) p = p.then(() => L('t' + i)); }; \
         const o = { get then() { L('get then: ' + site()); return undefined; } }; \
         const th = { then(r) { L('then'); r('T'); } }; \
         const value = async x => x, thenable = async () => th, promise = async () => Promise.resolve('P'), getter = async () => o; \
         const boom = async () => { throw 'boom' }; \
         const defaults = async (a = thrower()) => L('no llega'); \
         function thrower() { throw 'param' } \
         const a = value('v'); L(Object.getPrototypeOf(a) === Promise.prototype); a.then(L); \
         thenable().then(L); promise().then(L); getter().then(v => L(v === o)); \
         boom().catch(L); defaults().catch(L); tick(4); \
         boom(); (async () => { boom(); })();",
    );
    assert_eq!(got.0, "true | get then: at get then | v | then | true | boom | param | t0 | T | t1 | P | t2 | t3");
    assert_eq!(got.1, 2);
}

/// El primer `await` crea la corrutina con el marco como este: parametros, `this`, pila y el
/// `try` que lo envuelve.
#[test]
fn el_primer_await_guarda_el_marco_entero() {
    let got = trace(
        "const obj = { x: 7, async m(a, ...rest) { let k = a * 2; L(this.x + ' ' + k + ' ' + rest + ' ' + arguments.length); \
           await null; L(this.x + ' ' + k + ' ' + rest + ' ' + arguments.length + ' ' + a); \
           const p = Promise.resolve(); Object.defineProperty(p, 'constructor', { get() { throw 'ctor' } }); \
           try { await p; } catch (e) { L('atrapado ' + e); } await 1; return 'fin'; } }; \
         obj.m(3, 4, 5).then(L); \
         const leaf = async () => { await 0; L('hoja: ' + site()); }; const mid = async () => { await leaf(); }; \
         const top = async () => { L('antes'); await mid(); }; top();",
    );
    assert_eq!(got.0, "7 6 4,5 3 | antes | 7 6 4,5 3 3 | atrapado ctor | hoja: at leaf at async mid at async top | fin");
    assert_eq!(got.1, 0);
}
