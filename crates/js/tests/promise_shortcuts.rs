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

/// Con el `then` de fabrica, `all`, `allSettled`, `any` y `race` no crean funciones por elemento ni
/// promesa derivada; el orden, los resultados y las pilas asincronas son los mismos.
#[test]
fn los_combinadores_dan_lo_mismo_sin_crear_sus_funciones() {
    let got = trace(
        "const tick = n => { let p = Promise.resolve(); for (let i = 0; i < n; i++) p = p.then(() => L('t' + i)); }; \
         const later = v => new Promise(r => Promise.resolve().then(() => r(v))); \
         Promise.all([1, later(2), Promise.resolve(3)]).then(v => L('all ' + v)); \
         Promise.allSettled([1, Promise.reject(2)]).then(v => L(JSON.stringify(v))); \
         Promise.any([Promise.reject(3), later(4)]).then(v => L('any ' + v)); \
         Promise.any([Promise.reject(5)]).catch(e => L(e.constructor.name + ' ' + e.errors)); \
         Promise.race([later(6), 7]).then(v => L('race ' + v)); tick(4); \
         async function leaf() { await 0; await 0; await 0; await 0; L(site()); } \
         async function all() { await Promise.all([1, leaf()]); } \
         async function settled() { await Promise.allSettled([leaf()]); } \
         async function any() { await Promise.any([leaf()]); } \
         async function race() { await Promise.race([leaf()]); } \
         all(); settled(); any(); race();",
    );
    let stacks = "at leaf at async Promise.all (index 1) at async all | at leaf at async Promise.allSettled (index 0) at async settled \
        | at leaf at async Promise.any (index 0) at async any | at leaf at async race";
    let want = "t0 | [{\"status\":\"fulfilled\",\"value\":1},{\"status\":\"rejected\",\"reason\":2}] | AggregateError 5 | race 7 | t1 | all 1,2,3 | any 4 | t2 | t3 | ";
    assert_eq!(got.0, format!("{want}{stacks}"));
    assert_eq!(got.1, 0);
    // Lo que se rechaza sin manejador se sigue anunciando, una vez por combinador.
    let got = trace(
        "Promise.all([Promise.reject(1), Promise.reject(2)]); Promise.race([Promise.reject(3)]); \
         Promise.allSettled([Promise.reject(4)]); Promise.any([Promise.reject(5)]);",
    );
    assert_eq!(got, (String::new(), 3));
}

/// Todo lo que la pagina puede poner en medio se sigue viendo, en el mismo orden.
#[test]
fn los_combinadores_siguen_llamando_a_lo_que_la_pagina_ponga() {
    let got = trace(
        "const then = Promise.prototype.then; \
         Promise.prototype.then = function (...x) { L('then ' + x.map(f => typeof f + f.length)); return then.apply(this, x); }; \
         Promise.all([1]); Promise.race([2]); Promise.prototype.then = then; \
         const own = Promise.resolve(3); own.then = (ok) => { L('propio ' + typeof ok + ok.length); ok(30); ok(31); }; \
         Promise.all([own]).then(v => L('v ' + v)); \
         const c = Promise.resolve(4); Object.defineProperty(c, 'constructor', { get() { L('constructor'); return Promise; } }); \
         Promise.all([c]); \
         class P extends Promise { constructor(f) { L('new P'); super(f); } } \
         const s = Promise.resolve(5); s.constructor = { get [Symbol.species]() { L('species'); return P; } }; \
         Promise.all([s]).then(v => L('s ' + v));",
    );
    assert_eq!(got.0, "then function1,function1 | then function1,function1 | propio function1 | constructor | constructor | v 30 | species | new P | s 5");
    let got = trace(
        "const species = Object.getOwnPropertyDescriptor(Promise, Symbol.species); \
         Object.defineProperty(Promise, Symbol.species, { configurable: true, get() { L('species ' + (this === Promise)); return this; } }); \
         Promise.all([1]); Promise.resolve(2).then(); Object.defineProperty(Promise, Symbol.species, species);",
    );
    assert_eq!(got.0, "species true | species true");
    // El `then` del array de resultados se lee al resolver, y lo que lance rechaza el conjunto.
    let got = trace(
        "Object.defineProperty(Array.prototype, 'then', { configurable: true, get() { L('get then ' + this.length); throw 'x' + this.length; } }); \
         Promise.all([1, 2]).catch(e => L(e)); Promise.allSettled([1]).catch(e => L(e)); Promise.all([1]);",
    );
    assert_eq!(got, ("get then 2 | get then 1 | get then 1 | x2 | x1".into(), 1));
}

/// Los de otro realm crean sus resultados alli.
#[test]
fn los_combinadores_de_otro_realm_crean_sus_objetos_alli() {
    let mut rt = runtime();
    let other = rt.create_realm().unwrap();
    let g = rt.realm_global(other).unwrap();
    let main = rt.global_object();
    rt.set_property(main, "otro", g).unwrap();
    rt.eval(
        "var out = []; otro.Promise.allSettled([1]).then(v => { out.push(Object.getPrototypeOf(v[0]) === otro.Object.prototype, v instanceof otro.Array); }); \
         otro.Promise.any([otro.Promise.reject(1)]).catch(e => { out.push(e instanceof otro.AggregateError, e.errors instanceof otro.Array); });",
        "r.js",
    )
    .unwrap();
    rt.run_microtasks().unwrap();
    assert_eq!(ev_in(&mut rt, "out.join()"), "true,true,true,true");
}

/// Las funciones nativas con dato llevan su `length` y su `name`, y siguen sabiendo cual son.
#[test]
fn las_funciones_con_dato_conservan_nombre_longitud_y_dato() {
    let got = trace(
        "let res, rej; new Promise((a, b) => { res = a; rej = b; }).then(v => L('v ' + v)); \
         L([res, rej].map(f => JSON.stringify(f.name) + f.length + Reflect.ownKeys(f) + Object.keys(f).length).join(' ')); \
         const d = Object.getOwnPropertyDescriptor(res, 'name'); L([d.writable, d.enumerable, d.configurable].join()); rej('mal'); res(1); \
         Promise.resolve(2).finally(() => {}).then(L); Promise.reject(3).finally(() => {}).catch(L); \
         const { proxy, revoke } = Proxy.revocable({ a: 1 }, {}); revoke(); revoke(); try { proxy.a; } catch (e) { L(e.name); }",
    );
    assert_eq!(got.0, "\"\"1length,name0 \"\"1length,name0 | false,false,true | TypeError | 2 | 3");
}

/// Con el getter de especie de fabrica como propio del constructor, `then` no lo llama; heredado,
/// redefinido o puesto en un objeto que no construye, se consulta como siempre y el orden de las
/// microtareas es el mismo.
#[test]
fn then_consulta_la_especie_que_haya() {
    let got = trace(
        "const tick = n => { let p = Promise.resolve(); for (let i = 0; i < n; i++) p = p.then(() => L('t' + i)); }; tick(5); \
         class A extends Promise {} \
         class B extends Promise { static get [Symbol.species]() { L('species B'); return Promise; } } \
         L(A.resolve(1).then(v => (L('A ' + v), v)) instanceof A); L(B.resolve(2).then(v => L('B ' + v)) instanceof B); \
         const d = Object.getOwnPropertyDescriptor(Promise, Symbol.species); \
         Object.defineProperty(Promise, Symbol.species, { configurable: true, get() { L('species mine'); return A; } }); \
         L(Promise.resolve(3).then(v => L('mine ' + v)) instanceof A); \
         Object.defineProperty(Promise, Symbol.species, d); \
         const o = Object.defineProperty({}, Symbol.species, d); const p = Promise.resolve(4); p.constructor = o; \
         try { p.then(L) } catch (e) { L(e.name) } \
         p.constructor = undefined; p.then(v => L('undef ' + v)); \
         Promise.resolve(5).then(v => L('plain ' + v)).then(() => L('after plain'));",
    );
    assert_eq!(
        got.0,
        "true | species B | false | species mine | true | TypeError | t0 | A 1 | B 2 | mine 3 | undef 4 | plain 5 | t1 | after plain | t2 | t3 | t4"
    );
    assert_eq!(got.1, 0);
}
