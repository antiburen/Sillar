//! Setters escritos en JS, `call`, `apply`, funciones ligadas y `super()`: lo que el interprete
//! hace sin reentrar o sin listas intermedias se ve igual que por el camino general.
#![forbid(unsafe_code)]

mod common;
use common::{ev_in, runtime};
use sillar_js::{ErrorKind, RealmId, Runtime, Value};

/// Lo mismo con el recolector normal y en estres.
fn check(src: &str, want: &str) {
    for stress in [false, true] {
        let mut rt = runtime();
        if stress {
            rt.set_gc_stress(true);
        }
        assert_eq!(ev_in(&mut rt, src), want, "estres: {stress}");
    }
}

#[test]
fn un_setter_que_lanza_pasa_por_catch_y_finally() {
    check(
        "const o = { set x(v) { throw new RangeError('mal ' + v); } }, r = [];
         function f() { try { o.x = 1; r.push('no'); } catch (e) { r.push(e.message); } finally { r.push('fin'); } }
         function g() { try { try { o.x = 2; } finally { r.push('dentro'); } } catch (e) { r.push(e.name); } }
         function h() { o.x = 3; }
         f(); g();
         try { h(); } catch (e) { r.push(e.message, e.stack.includes('set x'), e.stack.includes('at h')); }
         const p = { set y(v) { try { null.a; } catch { this.z = v; } } };
         for (let i = 0; i < 3; i++) p.y = i;
         r.push(p.z);
         r.join()",
        "mal 1,fin,dentro,RangeError,mal 3,true,true,2",
    );
}

#[test]
fn un_setter_generador_o_async() {
    for stress in [false, true] {
        let mut rt = runtime();
        rt.set_gc_stress(stress);
        let first = ev_in(
            &mut rt,
            "var r = []; const o = {};
             Object.defineProperty(o, 'g', { set: function* () { r.push('no corre'); } });
             Object.defineProperty(o, 'a', { set: async function (v) { r.push('antes ' + v); await null; r.push('despues ' + v); } });
             Object.defineProperty(o, 'mal', { set: async function () { throw new Error('rechazo'); } });
             r.push('gen ' + (o.g = 5));
             r.push('async ' + (o.a = 7));
             o.mal = 1; r.push('sigue');
             r.join()",
        );
        assert_eq!(first, "gen 5,antes 7,async 7,sigue", "estres: {stress}");
        rt.run_microtasks().unwrap();
        assert_eq!(ev_in(&mut rt, "r.join()"), "gen 5,antes 7,async 7,sigue,despues 7", "estres: {stress}");
    }
}

#[test]
fn el_this_de_un_setter() {
    check(
        "const r = [];
         Object.defineProperty(Number.prototype, 'laxo', { set: function (v) { r.push(typeof this, this == 4, v); }, configurable: true });
         Object.defineProperty(Number.prototype, 'estricto', { set: function (v) { 'use strict'; r.push(typeof this, v); }, configurable: true });
         const o = { set l(v) { r.push(this === o); }, set s(v) { 'use strict'; r.push(this === o); } };
         let n = 4; n.laxo = 1; n.estricto = 2; o.l = 1; o.s = 1;
         r.join()",
        "object,true,1,number,2,true,true",
    );
}

#[test]
fn una_asignacion_vale_lo_asignado_y_no_lo_que_devuelve_el_setter() {
    check(
        "const o = { _s: undefined, set s(v) { this._s = v; return 'tirado'; }, get s() { return this._s; } }, r = [];
         let x = (o.s = 3); r.push(x, o._s);
         x = (o.s += 4); r.push(x, o._s);
         o._s = null; x = (o.s ??= 9); r.push(x, o._s);
         x = (o.s ??= 100); r.push(x, o._s);
         r.push(o.s ||= 5);
         x = (o.s &&= 'y'); r.push(x, o._s);
         r.push(o.s++, o._s);
         for (let i = 0; i < 3; i++) r.push(o.s = i);
         r.join()",
        "3,3,7,7,9,9,9,9,9,y,y,NaN,NaN,0,1,2",
    );
}

#[test]
fn setters_heredados_super_y_reflect_set() {
    check(
        "class A { set v(x) { this.got = x; this.who = this.constructor.name; } }
         class B extends A {}
         class C extends B { set w(x) { super.v = x + 1; } }
         const b = new B(), c = new C(); b.v = 1; c.v = 2;
         const r = [b.got, b.who, c.got, c.who];
         c.w = 5; r.push(c.got, c.who);
         const base = { set z(v) { this.zz = v; } };
         const d = Object.create(Object.create(base)); d.z = 4;
         r.push(d.zz, Object.hasOwn(d, 'zz'), 'zz' in base);
         const recv = {}; r.push(Reflect.set(base, 'z', 8, recv), recv.zz, base.zz);
         const ro = Object.create({ get q() { return 1; } });
         ro.q = 2; r.push(ro.q);
         (function () { 'use strict'; try { ro.q = 3; } catch (e) { r.push(e.name); } })();
         const e = {};
         Object.defineProperty(e, 'atado', { set: function (v) { r.push(this.n, v); }.bind({ n: 'atado' }) });
         Object.defineProperty(e, 'clase', { set: class K {} });
         e.atado = 6;
         try { e.clase = 1; } catch (x) { r.push(x.name); }
         r.join()",
        "1,B,2,C,6,C,4,true,false,true,8,,1,TypeError,atado,6,TypeError",
    );
}

#[test]
fn proxy_y_typed_array_por_su_camino() {
    check(
        "const r = [];
         const target = { set x(v) { r.push('setter', v, this === p); } };
         const p = new Proxy(target, {});
         p.x = 1;
         const q = Object.create(new Proxy({}, { set(t, k, v) { r.push('trampa', String(k), v); return true; } }));
         q.y = 2;
         const ta = new Uint8Array(2); ta.x = 3; ta.Infinity = 4;
         r.push(ta.x, ta.Infinity, Object.keys(ta).join('.'));
         const hijo = Object.create(ta); hijo.z = 9; r.push(hijo.z);
         r.join()",
        "setter,1,true,trampa,y,2,3,,0.1.x,9",
    );
}

/// Runtime con un segundo realm publicado como `otro`, que ve al primero como `uno`.
fn two() -> (Runtime, RealmId) {
    let mut rt = runtime();
    let other = rt.create_realm().unwrap();
    let g = rt.realm_global(other).unwrap();
    let mg = rt.global_object();
    rt.set_property(mg, "otro", g).unwrap();
    rt.set_property(g, "uno", mg).unwrap();
    (rt, other)
}

#[test]
fn setters_call_y_super_de_otra_ventana_corren_en_la_suya() {
    for stress in [false, true] {
        let (mut rt, other) = two();
        rt.set_gc_stress(stress);
        let prev = rt.enter_realm(other).unwrap();
        ev_in(
            &mut rt,
            "var o = { set x(v) { this.r = [v, Array === uno.Array, new Error() instanceof Error].join('.'); } };
             var C = class { set y(v) { throw new TypeError('alla ' + v); } };
             var inst = new C();
             var f = function () { return Array === uno.Array; };
             var Base = class { constructor() { this.a = []; } };",
        );
        rt.enter_realm(prev).unwrap();
        let got = ev_in(
            &mut rt,
            "const r = [];
             for (let i = 0; i < 4; i++) otro.o.x = i;
             r.push(otro.o.r);
             try { otro.inst.y = 1; } catch (e) { r.push(e instanceof otro.TypeError, e instanceof TypeError, e.message); }
             r.push(otro.f.call(null), otro.f.apply(null, []), otro.f.bind(null)());
             class H extends otro.Base { constructor() { super(); this.b = []; } }
             const h = new H();
             r.push(h instanceof H, h.a instanceof otro.Array, h.b instanceof Array);
             r.join()",
        );
        assert_eq!(got, "3.false.true,true,false,alla 1,false,false,false,true,true,true", "estres: {stress}");
    }
}

#[test]
fn la_recursion_sin_fin_es_un_range_error() {
    let mut rt = runtime();
    let got = ev_in(
        &mut rt,
        "const r = [], probar = f => { try { f(); r.push('nada'); } catch (e) { r.push(e.name); } };
         const o = { set x(v) { this.x = v + 1; } };
         probar(() => { o.x = 0; });
         const p = { set y(v) { this.z; }, get z() { this.y = 1; } };
         probar(() => { p.y = 0; });
         function c() { return c.call(null); }
         function a() { return a.apply(null, [1]); }
         const l = (function () { return l(); }).bind(null);
         probar(c); probar(a); probar(l);
         class A { constructor() { new B(); } }
         class B extends A { constructor() { super(); } }
         probar(() => new B());
         const q = { set v(x) { this.w = x; } }; q.v = 5; r.push(q.w);
         r.join()",
    );
    assert_eq!(got, "RangeError,RangeError,RangeError,RangeError,RangeError,RangeError,5");
}

/// Sin bucles ni llamadas: solo setters que se asignan, en numero exponencial. Tiene que poder
/// cortarse igual.
#[test]
fn una_pagina_colgada_en_setters_se_interrumpe() {
    for src in [
        "var n = 0; const o = { set x(v) { n++; if (n === 100) corta(); if (v < 60) { this.x = v + 1; this.x = v + 1; } } }; o.x = 0",
        "var n = 0; const o = { set x(v) { n++; if (n === 100) corta(); } }; for (;;) o.x = 1",
    ] {
        let mut rt = runtime();
        rt.register_function("corta", 0, |rt, _| {
            rt.interrupt_handle().interrupt();
            Ok(Value::UNDEFINED)
        });
        let e = rt.eval(src, "t.js").unwrap_err();
        assert_eq!(e.kind, ErrorKind::Interrupted, "{src}");
        rt.interrupt_handle().clear();
        let n: f64 = ev_in(&mut rt, "n").parse().unwrap();
        assert!(n < 20_000.0, "{n} setters despues de pedir la interrupcion: {src}");
    }
}

#[test]
fn apply_lee_la_lista_como_siempre() {
    check(
        "const f = function () { return Array.prototype.map.call(arguments, String).join('|') + ' ' + arguments.length + ' ' + (1 in arguments); };
         const cuantos = function () { return arguments.length; };
         const r = [];
         r.push(f.apply(null, [1, , 3]));
         const d = [1, 2, 3]; delete d[1]; r.push(f.apply(null, d));
         Array.prototype[1] = 'p'; r.push(f.apply(null, [1, , 3])); delete Array.prototype[1];
         const log = [];
         const h = [1, 2, 3];
         Object.defineProperty(h, 1, { get() { log.push('leo 1'); h[2] = 'c'; h.push('mas'); return 'g'; }, configurable: true });
         r.push(f.apply(null, h), log.join());
         const like = { get length() { log.push('length'); return 3; }, get 0() { log.push('0'); return 'a'; }, get 1() { log.push('1'); return 'b'; }, get 2() { log.push('2'); return 'c'; } };
         log.length = 0; r.push(f.apply(null, like), log.join());
         r.push(cuantos.apply(null, new Array(200000).fill(1)));
         try { cuantos.apply(null, new Array(1 << 20).fill(1)); r.push('cabe'); } catch (e) { r.push(e.name); }
         try { cuantos.apply(null, { length: 2 ** 30 }); r.push('cabe'); } catch (e) { r.push(e.name); }
         const a = [1, 2]; r.push((function (x, y) { a.length = 0; return x + y; }).apply(null, a));
         (function () { r.push(cuantos.apply(null, arguments)); })(1, 2, 3);
         r.join(';')",
        "1|undefined|3 3 true;1|undefined|3 3 true;1|p|3 3 true;1|g|c 3 true;leo 1;a|b|c 3 true;length,0,1,2;200000;RangeError;RangeError;3;3",
    );
}

#[test]
fn call_ligadas_y_spread_entregan_sus_argumentos() {
    check(
        "function f() { return [this && this.n, ...arguments].join(':'); }
         const o = { n: 'o' }, r = [];
         r.push(f.call(o), f.call(o, 1, 2, 3), f.call(), f.call(null, 4));
         const g = f.bind(o, 'a', 'b'), h = g.bind({ n: 'no' }, 'c');
         r.push(g(), h('d'), h.call({ n: 'x' }, 'e'), h.apply(null, ['f', 'g']), f(...[1, , 3]), new (f.bind(o, 1))(2) instanceof f);
         const muchos = [];
         for (let i = 0; i < 100; i++) muchos.push({ i });
         const sum = (...a) => a.reduce((s, x) => s + x.i, 0);
         r.push(sum.apply(null, muchos), sum.call(null, ...muchos), sum.bind(null, ...muchos)(...muchos), sum(...muchos));
         r.push(String.prototype.concat.call('a', 'b', 'c'), Math.max.apply(null, [3, 9, 1]), Math.max.call(null));
         r.join(';')",
        "o;o:1:2:3;;:4;o:a:b;o:a:b:c:d;o:a:b:c:e;o:a:b:c:f:g;:1::3;true;4950;4950;9900;4950;abc;9;-Infinity",
    );
}

#[test]
fn super_de_clases_y_de_lo_que_no_es_una_clase() {
    check(
        "class A { constructor(a) { this.a = a; this.nt = new.target.name; } }
         class B extends A { x = 'campo'; constructor() { super(1); this.b = this.x + this.a; } }
         class C extends B {}
         const r = [], c = new C(); r.push(c.a, c.nt, c.b, c instanceof A);
         class D extends A { constructor() { try { this.z = 1; } catch (e) { r.push(e.name); } super(2); try { super(3); } catch (e) { r.push(e.name); } } }
         r.push(new D().a);
         const P = new Proxy(C, { get(t, k) { if (k === 'prototype') r.push('prototype'); return t[k]; } });
         r.push(Reflect.construct(C, [], P).a);
         class E extends Array {} r.push(new E(3).length);
         class F extends Object { constructor() { super(); this.ok = true; } } r.push(new F().ok);
         function G() { this.g = 'g'; } class H extends G {} r.push(new H().g);
         class K extends A { constructor(...a) { super(...a); } } r.push(new K(9).a);
         class Y { constructor() { this.s = new Error().stack; } } class X extends Y { constructor() { super(); } }
         const s = new X().s; r.push(s.includes('new Y'), s.includes('new X'));
         const M = class extends (class { constructor() { throw new Error('dentro'); } }) {};
         try { new M(); } catch (e) { r.push(e.message); }
         r.join()",
        "1,C,campo1,true,ReferenceError,ReferenceError,2,prototype,1,3,true,g,9,true,true,dentro",
    );
}

#[test]
fn un_proxy_sin_trampa_construct_pasa_new_target_tal_cual() {
    check(
        "const r = [];
         let nt;
         class C { constructor() { nt = new.target; } }
         const espia = { get(t, k, rc) { if (k === 'prototype') r.push('prototype'); return Reflect.get(t, k, rc); } };
         const P = new Proxy(C, espia);
         const a = new P(); r.push(nt === P, a instanceof C);
         const PP = new Proxy(P, {}); new PP(); r.push(nt === PP);
         Reflect.construct(P, []); r.push(nt === P);
         Reflect.construct(P, [], C); r.push(nt === C);
         new (P.bind(null))(); r.push(nt === P);
         class D extends P {} new D(); r.push(nt === D);
         r.push(new (new Proxy(Array, {}))(3).length);
         const otra = { m() {} };
         const Q = new Proxy(function () {}, { get(t, k) { return k === 'prototype' ? otra : t[k]; } });
         r.push(Object.getPrototypeOf(new Q()) === otra, Object.getPrototypeOf(new (new Proxy(function () {}, { get: () => 1 }))()) === Object.prototype);
         const { proxy, revoke } = Proxy.revocable(function () {}, { get() { revoke(); return 1; } });
         try { new proxy(); r.push('no'); } catch (e) { r.push(e.name); }
         r.join()",
        "prototype,true,true,prototype,true,prototype,true,true,prototype,true,prototype,true,3,true,true,TypeError",
    );
}

#[test]
fn el_spread_lee_por_el_iterador_del_array() {
    check(
        "const r = [], junta = (...a) => a.map(String).join('|'), s = a => { try { return junta(...a) + '/' + [...a].map(String).join('|'); } catch (e) { return e.name; } };
         class X extends Array { *[Symbol.iterator]() { yield 9; } }
         r.push(s(X.of(1, 2)));
         const a = [1, 2]; a[Symbol.iterator] = function* () { yield 'propio'; }; r.push(s(a));
         const b = [1, 2]; Object.setPrototypeOf(b, { [Symbol.iterator]: function* () { yield 'heredado'; } }); r.push(s(b));
         const c = [1, 2]; Object.setPrototypeOf(c, null); r.push(s(c));
         Array.prototype[1] = 'p'; r.push(s([1, , 3])); delete Array.prototype[1];
         r.push(s([1, , 3]));
         const d = [1, 2, 3]; Object.defineProperty(d, 1, { get() { d.push('mas'); return 'g'; } }); r.push(junta(...d), d.length);
         const e = [1, 2]; e.otra = 'x'; r.push(s(e));
         r.push(s([1, 2, 3]));
         const larga = [1, 2, 3, 4]; Array.prototype[2] = 'q'; delete larga[2]; const todo = Math.max(...larga); delete Array.prototype[2]; r.push(todo);
         r.join(';')",
        "9/9;propio/propio;heredado/heredado;TypeError;1|p|3/1|p|3;1|undefined|3/1|undefined|3;1|g|3|mas;4;1|2/1|2;1|2|3/1|2|3;NaN",
    );
}

#[test]
fn un_solo_spread_entrega_los_valores_y_no_la_lista() {
    check(
        "const r = [], a = [1, 2];
         const resto = (...x) => { x.push('r'); x[0] = 'r'; return x; }, args = function () { arguments[0] = 's'; return arguments.length; };
         const toca = (p) => { a.push(3); p = 'p'; return [p, a.length].join(); };
         r.push(resto(...a).join(), args(...a), a.join(), toca(...a), a.join());
         class A { constructor(...x) { x.push(0); this.n = x.length; } } class B extends A { constructor(...x) { super(...x); this.m = x.length; } }
         const b = new B(...a); r.push(b.n, b.m, a.length, new A(...a).n, Math.max(...a), resto(...'ab').join());
         function* g() { yield 7; yield 8; } r.push(resto(...g()).join());
         let veces = 0; const propio = [1]; propio[Symbol.iterator] = function* () { veces++; yield 'i'; };
         const ligada = resto.bind(null), proxy = new Proxy(resto, {});
         r.push(resto(...propio).join(), ligada(...propio).join(), proxy(...propio).join(), veces);
         const original = Array.prototype[Symbol.iterator];
         Array.prototype[Symbol.iterator] = function () { veces++; return original.call(this); };
         veces = 0; ligada(...a); new A(...a); resto(...a); r.push(veces);
         Array.prototype[Symbol.iterator] = original;
         for (const x of [undefined, 1, {}]) { try { resto(...x); r.push('mal'); } catch (e) { r.push(e.constructor.name); } }
         r.join(' ')",
        "r,2,r 2 1,2 p,3 1,2,3 4 3 3 4 3 r,b,r r,8,r r,r r,r r,r 3 3 TypeError TypeError TypeError",
    );
}

#[test]
fn call_apply_y_ligadas_apilan_el_destino() {
    check(
        "const r = [], f = function (...a) { return [this === globalThis ? 'g' : typeof this, ...a].join(':'); };
         const s = function () { 'use strict'; return typeof this + arguments.length; };
         r.push(f.call(), f.call(5, 1), f.apply(), f.apply(null, undefined), s.call(5), s.apply('x', [1, 2]), s.bind()(3));
         r.push(f.bind(1).bind(2, 'a').call(3, 'b'), f.apply(o => 0, [, 4]), f.apply(1, { length: 2, 0: 'n' }));
         r.push(f.call.call(f, null, 'c'), Math.max.call(null, 1, 9), Math.max.bind(null, 7)(2));
         (function () { r.push(f.apply(null, arguments)); })(8, 6);
         function cuenta(n) { return n ? cuenta.call(null, n - 1) + 1 : 0; } r.push(cuenta(3000));
         const lista = [1, 2]; const muta = function (x) { lista.push(x); return [...arguments].join(); }; r.push(muta.apply(null, lista), lista.join());
         class K {} for (const h of [() => K.call(null), () => K.apply(null, []), () => K.bind(null)(), () => f.apply(null, 1)]) {
             try { h(); r.push('mal'); } catch (e) { r.push(e.name); }
         }
         r.join(' ')",
        "g object:1 g g number0 string2 undefined1 object:a:b function::4 object:n: g:c 9 7 g:8:6 3000 1,2 1,2,1 TypeError TypeError TypeError TypeError",
    );
}
