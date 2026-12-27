//! El orden de las microtareas con `await`, `then` y generadores asincronos, comparado con lo que
//! da Chrome, y las cajas de promesas y corrutinas que se reutilizan.
#![forbid(unsafe_code)]

mod common;
use common::{ev_in, runtime};

const SCRIPT: &str = r#"const out = {}; const put = (k, v) => { out[k] = String(v); };
(async () => {
const qm = f => { Promise.resolve().then(f); };
const log = [];
const L = x => log.push(x);
const tick = async (name, n) => { for (let i = 0; i < n; i++) { await undefined; L(name + i); } };
const chain = (name, n) => { let p = Promise.resolve(); for (let i = 0; i < n; i++) p = p.then(() => L(name + i)); return p; };
const run = async (key, start) => { log.length = 0; const all = start(); await Promise.all(all); for (let i = 0; i < 12; i++) await null; put(key, log.join(' ')); };

await run('primitivos', () => {
  const a = async (n, v) => { L(n + '<'); const r = await v; L(n + '>' + typeof r); await v; L(n + '>>'); };
  return [chain('t', 6), a('num', 1), a('str', 'x'), a('und', undefined), a('nul', null), a('bool', false), a('sym', Symbol('s')), a('big', 1n), a('obj', {}), a('prom', Promise.resolve(2))];
});
await run('thenables', () => {
  const thenable = { then(r) { L('then'); r(1); } };
  const a = async (n, v) => { const r = await v; L(n + r); };
  let release; const pending = new Promise(r => { release = r; });
  const later = a('pend', pending); qm(() => { L('qm'); release(9); });
  return [chain('t', 5), a('th', thenable), a('num', 7), later, a('fn', Object.assign(() => 0, { then(r) { r('F'); } }))];
});
await run('then en primitivos', () => {
  Number.prototype.then = function (r) { L('Number.then'); r(0); };
  Object.defineProperty(Object.prototype, 'then', { configurable: true, get() { L('get then ' + typeof this); return undefined; } });
  const a = async (n, v) => { const r = await v; L(n + '=' + r); };
  const all = [a('num', 5), a('str', 'y'), a('bool', true)];
  delete Object.prototype.then; delete Number.prototype.then;
  return [chain('t', 3), ...all];
});
await run('Promise cambiado', () => {
  const then = Promise.prototype.then, resolve = Promise.resolve, C = Promise.prototype.constructor, Real = Promise;
  const all = [chain('t', 4)];
  Promise.prototype.then = function (...x) { L('then cambiado'); return then.apply(this, x); };
  Promise.resolve = function (v) { L('resolve cambiado'); return resolve.call(this, v); };
  Object.defineProperty(Promise.prototype, 'constructor', { configurable: true, get() { L('constructor'); return C; } });
  const a = async (n, v) => { await v; L(n); await 'z'; L(n + 'z'); };
  all.push(a('num', 1), a('und'), a('prom', new Real(r => r(1))));
  Real.prototype.then = then; Real.resolve = resolve;
  Object.defineProperty(Real.prototype, 'constructor', { configurable: true, writable: true, value: C });
  return all;
});
await run('generador asincrono', () => {
  async function* g(n) { L(n + 'a'); await 1; L(n + 'b'); yield 2; L(n + 'c'); await 'x'; L(n + 'd'); yield await 3; L(n + 'e'); return 4; }
  const use = async n => { for await (const v of g(n)) L(n + v); L(n + 'fin'); };
  const many = async () => { const it = g('m'); const rs = await Promise.all([it.next(), it.next(), it.next(), it.next()]); L(rs.map(r => r.value + ':' + r.done).join(',')); };
  return [chain('t', 14), use('u'), many(), tick('k', 8)];
});
await run('for await', () => {
  const use = async (n, list) => { for await (const v of list) L(n + String(v)); };
  return [chain('t', 10), use('p', [1, 2, 3]), use('q', ['a', Promise.resolve('b'), undefined]), tick('k', 6)];
});
await run('rechazos', () => {
  const a = async n => { try { await Promise.reject(n); } catch (e) { L('catch ' + e); } await 2; L(n + ' sigue'); throw n + ' fin'; };
  const p = a('r'), q = a('s');
  return [chain('t', 8), p.catch(e => L(e)), q.then(null, e => L(e))];
});
await run('varias reacciones', () => {
  let ok, bad; const p = new Promise((r, j) => { ok = r; }), q = new Promise((r, j) => { bad = j; });
  const all = [];
  for (let i = 0; i < 1; i++) all.push(p.then(v => L('uno' + v)));
  const two = new Promise(r => qm(r)); all.push(two.then(() => L('dos a')), two.then(() => L('dos b')));
  for (let i = 0; i < 7; i++) all.push(p.then(v => L('p' + i + v)));
  all.push((async () => { try { await q; } catch (e) { L('await q ' + e); } })(), q.catch(e => L('q1 ' + e)), q.then(null, e => L('q2 ' + e)), q.finally(() => L('q fin')).catch(() => {}));
  all.push((async () => { L('await p ' + await p); })());
  qm(() => { ok(1); all.push(p.then(() => L('tarde'))); bad('X'); });
  return all;
});
await run('await en medio', () => {
  const a = async n => { let s = 0; for (let i = 0; i < 4; i++) { s += await i; L(n + i); } return s; };
  const b = async n => { L(n + (await a(n + '-'))); };
  return [a('x'), b('y'), chain('t', 9), b('z')];
});
})().then(() => { globalThis.result = out; });"#;

/// Lo que escribe Chrome con el mismo script.
const CHROME: &[(&str, &str)] = &[
    (
        "primitivos",
        "num< str< und< nul< bool< sym< big< obj< prom< t0 num>number str>string und>undefined nul>object bool>boolean sym>symbol big>bigint obj>object prom>number t1 num>> str>> und>> nul>> bool>> sym>> big>> obj>> prom>> t2 t3 t4 t5",
    ),
    ("thenables", "qm t0 then num7 pend9 t1 th1 fnF t2 t3 t4"),
    ("then en primitivos", "num=5 str=y bool=true t0 t1 t2"),
    ("Promise cambiado", "constructor t0 num und prom t1 numz undz promz t2 t3"),
    (
        "generador asincrono",
        "ua ma t0 ub mb k0 t1 mc k1 t2 u2 uc md k2 t3 ud k3 t4 me k4 t5 k5 t6 u3 ue k6 t7 2:false,3:false,4:true,undefined:true k7 t8 ufin t9 t10 t11 t12 t13",
    ),
    ("for await", "t0 k0 t1 p1 qa k1 t2 k2 t3 p2 qb k3 t4 k4 t5 p3 qundefined k5 t6 t7 t8 t9"),
    ("rechazos", "catch r catch s t0 r sigue s sigue t1 r fin s fin t2 t3 t4 t5 t6 t7"),
    ("varias reacciones", "dos a dos b uno1 p01 p11 p21 p31 p41 p51 p61 await p 1 tarde await q X q1 X q2 X q fin"),
    ("await en medio", "x0 y-0 t0 z-0 x1 y-1 t1 z-1 x2 y-2 t2 z-2 x3 y-3 t3 z-3 y6 t4 z6 t5 t6 t7 t8"),
];

#[test]
fn el_orden_es_el_de_chrome() {
    let mut rt = runtime();
    rt.eval(SCRIPT, "orden.js").unwrap();
    rt.run_microtasks().unwrap();
    for (key, want) in CHROME {
        let got = ev_in(&mut rt, &format!("result[{key:?}]"));
        assert_eq!(&got, want, "{key}");
    }
}

/// Lo que se crea con la caja de una promesa o de una corrutina liberada empieza de cero.
#[test]
fn las_promesas_y_corrutinas_reutilizadas_empiezan_de_cero() {
    let mut rt = runtime();
    let churn = "var seen = []; (function () { const g = async x => { await x; return x; }; \
        for (let i = 0; i < 3000; i++) { const p = g(i); p.then(v => v); p.then(v => v); Promise.reject(i).catch(() => 0); } })()";
    let fresh = "var out = [], done = 0; (function () { for (let i = 0; i < 3000; i++) { \
        new Promise(() => {}).then(() => seen.push('cumplida'), () => seen.push('rechazada')); \
        (async () => { out.push(await i); })().then(v => { done += v === undefined; }); \
        const gen = (function* () { const a = i; yield a; yield a + 1; })(); \
        if (gen.next().value + gen.next().value !== 2 * i + 1 || !gen.next().done) seen.push('generador ' + i); } })()";
    for _ in 0..3 {
        rt.eval(churn, "churn.js").unwrap();
        rt.run_microtasks().unwrap();
        rt.collect_garbage();
        rt.eval(fresh, "fresh.js").unwrap();
        rt.run_microtasks().unwrap();
        assert_eq!(ev_in(&mut rt, "[seen.join(), out.length, done, out.reduce((a, b) => a + b, 0)].join('|')"), "|3000|3000|4498500");
    }
}
