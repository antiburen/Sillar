//! Caminos rapidos del interprete: hacen lo mismo que el general, y ahorran lo que dicen.
#![forbid(unsafe_code)]

mod common;
use common::{check, ev, ev_in, runtime};

#[test]
fn copia_de_un_objeto_con_puntos_suspensivos() {
    check(&[
        ("const o = {a: 1, b: 2, c: 3, d: 4, e: 5}; const p = {...o, f: 6}; p.a = 9; Object.entries(p).join(';') + '|' + o.a", "a,9;b,2;c,3;d,4;e,5;f,6|1"),
        ("const o = {a: 1, get b() { return this.a + 1 }}; const p = {...o}; Object.getOwnPropertyDescriptor(p, 'b').value", "2"),
        ("const o = Object.defineProperty({a: 1}, 'h', {value: 2, enumerable: false}); Object.keys({...o}).join()", "a"),
        (
            "const o = Object.defineProperty({}, 'r', {value: 1, enumerable: true}); const d = Object.getOwnPropertyDescriptor({...o}, 'r'); [d.writable, d.configurable].join()",
            "true,true",
        ),
        ("const s = Symbol('s'); const p = {...{x: 1, [s]: 2}}; p[s] + p.x", "3"),
        ("const p = {...{b: 1, 2: 'dos', a: 2, 1: 'uno'}}; Object.keys(p).join()", "1,2,b,a"),
        (
            "const o = JSON.parse('{\"__proto__\": 1}'); const p = {...o}; [Object.keys(p).join(), Object.getPrototypeOf(p) === Object.prototype].join()",
            "__proto__,true",
        ),
        ("const o = Object.freeze({a: 1}); const p = {...o}; p.a = 2; p.b = 3; p.a + p.b", "5"),
        ("Object.keys({z: 0, ...{a: 1}, ...{a: 2, b: 3}}).join() + {...{a: 1}, ...{a: 2}}.a", "z,a,b2"),
        ("JSON.stringify([{...null}, {...undefined}, {...'ab'}, {...[7]}, {...5}])", "[{},{},{\"0\":\"a\",\"1\":\"b\"},{\"0\":7},{}]"),
        (
            "let n = 0; Object.defineProperty(Object.prototype, 'a', {set() { n++ }, configurable: true}); const p = {...{a: 1}}; [n, p.a, Object.keys(p).join()].join()",
            "0,1,a",
        ),
    ]);
}

#[test]
fn puntos_suspensivos_sobre_un_array() {
    check(&[
        ("const a = [1, 2, 3, 4, 5]; const b = [0, ...a, 6, ...a]; b.length + ':' + b.join('')", "12:012345612345"),
        ("const a = [1, , 3]; const b = [...a]; [b.length, 1 in b, String(b[1])].join()", "3,true,undefined"),
        ("Array.prototype[1] = 'p'; const b = [...[0, , 2]]; b.join()", "0,p,2"),
        ("const a = [1, 2]; const b = [...a]; b.push(3); a.length + b.length", "5"),
        ("const a = []; const b = [...a, ...a]; b.length + (b.push(1), b.join())", "01"),
        ("const a = [{}]; const b = [...a, ...a]; b[0] === a[0] && b[1] === a[0]", "true"),
        ("function f() { return [...arguments, ...arguments] } f(1, 2).join()", "1,2,1,2"),
        (
            "const it = Array.prototype[Symbol.iterator]; Array.prototype[Symbol.iterator] = function () { return [9][Symbol.iterator === 0 ? 0 : 'values']() }; let r; try { Array.prototype[Symbol.iterator] = function* () { yield 'x' }; r = [...[1, 2]].join() } finally { Array.prototype[Symbol.iterator] = it } r",
            "x",
        ),
        ("class M extends Array {} const m = M.of(1, 2, 3); [...m, ...m].length", "6"),
        ("const f = (...x) => x; const a = [1, 2, 3]; const r = f(...a, ...a); r.push(0); r.join('') + a.join('')", "1231230123"),
    ]);
}

#[test]
fn plantillas_de_cualquier_largo() {
    check(&[
        ("const n = 7; `<li id=\"i${n}\">${'x'}</li>`", "<li id=\"i7\">x</li>"),
        ("const e = ''; `${e}` + `${e}${e}` + `a${e}` + `${e}b` + `${'solo'}${e}`", "absolo"),
        // Alrededor de los cortes: en la celda, plana y en rope.
        (
            "let bad = []; for (const n of [1, 21, 22, 23, 39, 40, 41, 255, 256, 257, 5000]) { const a = 'a'.repeat(n), s = `[${a}|${n}]${a}`; if (s !== '['.concat(a, '|', n, ']', a) || s.length !== 2 * n + 3 + String(n).length) bad.push(n) } bad.join()",
            "",
        ),
        ("const w = 'ñ€😀'; const s = `${'a'}${w}${1}${w}${'z'}`; s === 'a' + w + 1 + w + 'z' && s.length", "11"),
        ("const r = 'x'.repeat(30) + 'y'.repeat(30); `<${r}>${r.slice(5, 9)}<` === '<' + r + '>xxxx<'", "true"),
        ("let log = []; const o = k => ({toString() { log.push(k); return k }}); `${o('a')}-${o('b')}` + log", "a-ba,b"),
        ("try { `a${Symbol()}b` } catch (e) { e.name }", "TypeError"),
        ("`${1}${2}${3}${4}${5}${6}${7}${8}${9}${10}${11}${12}${13}${14}${15}${16}${17}${18}`", "123456789101112131415161718"),
    ]);
}

/// Una plantilla corta hace una sola cadena, no una por cada pieza que anade.
#[test]
fn una_plantilla_corta_no_crea_cadenas_intermedias() {
    let mut rt = runtime();
    ev_in(&mut rt, "globalThis.keep = []; globalThis.p = ['elemento número ', ' de la lista ', ' con clase ', ' y fin']");
    rt.collect_garbage();
    let before = rt.heap_stats().strings.0;
    ev_in(&mut rt, "for (let i = 0; i < 1000; i++) keep.push(`${p[0]}${i}${p[1]}${i}${p[2]}${p[3]}`)");
    let made = rt.heap_stats().strings.0 - before;
    // Las mil plantillas y los dos numeros de cada una; de dos en dos saldrian otras cinco mil.
    assert!(made < 3_500, "{made} cadenas");
}

/// Con la expresion sin modificar no se leen `flags` ni `exec`; en cuanto algo cambia, si.
#[test]
fn expresiones_sin_modificar_y_modificadas() {
    check(&[
        ("const r = /(?<k>\\w+)=(\\w+)/; const m = 'a=1&b=2'.match(r); [m[0], m[1], m.groups.k, m.index, r.lastIndex].join()", "a=1,a,a,0,0"),
        ("const r = /a/y; r.lastIndex = 1; const m = 'xaa'.match(r); [m.index, r.lastIndex].join()", "1,2"),
        (
            "const r = /a/y; r.lastIndex = 1; [r.test('xaa'), r.lastIndex, r.test('xaa'), r.lastIndex, r.test('xaa'), r.lastIndex].join()",
            "true,2,true,3,false,0",
        ),
        ("const r = /a/g; [r.test('aa'), r.test('aa'), r.test('aa'), r.lastIndex].join()", "true,true,false,0"),
        ("const r = /a/; r.lastIndex = 9; [r.test('ba'), 'ba'.match(r).index, r.lastIndex].join()", "true,1,9"),
        ("const r = /a/; r.exec = () => ['mio']; 'xx'.match(r)[0] + r.test('xx')", "miotrue"),
        ("const r = /a/g; r.exec = () => null; [r.test('aa'), String('aa'.match(r))].join()", "false,null"),
        // Redefinir en el prototipo despues de haber usado el camino corto.
        (
            "const r = /a/; 'aa'.match(r); let log = []; Object.defineProperty(RegExp.prototype, 'flags', {get() { log.push('flags'); return '' }}); 'aa'.match(r).join() + log",
            "aflags",
        ),
        (
            "const r = /a/; 'aa'.match(r); const e = RegExp.prototype.exec; let n = 0; RegExp.prototype.exec = function (s) { n++; return e.call(this, s) }; 'aa'.match(r); r.test('a'); n",
            "2",
        ),
        (
            "const r = /a/; 'aa'.match(r); let n = 0; Object.defineProperty(RegExp.prototype, 'global', {get() { n++; return false }}); 'aa'.match(r).join() + n",
            "a1",
        ),
    ]);
}

#[test]
fn uri_y_normalizacion_de_todo_latin1() {
    check(&[
        ("encodeURIComponent('a b\\u0000\\u007f\\u0080\\u00ff\\u0100\\u20ac\\ud83d\\ude00')", "a%20b%00%7F%C2%80%C3%BF%C4%80%E2%82%AC%F0%9F%98%80"),
        (
            "let bad = 0; for (let c = 0; c < 0x3000; c += 7) { const s = String.fromCharCode(c, 0x41, c); if (decodeURIComponent(encodeURIComponent(s)) !== s) bad++ } bad",
            "0",
        ),
        ("try { encodeURIComponent('a\\ud800') } catch (e) { e.name }", "URIError"),
        // Componer no cambia nada de Latin-1: lo mismo que pasando por la descompuesta.
        (
            "let bad = []; for (let c = 0; c < 256; c++) { const s = 'e' + String.fromCharCode(c) + 'o'; if (s.normalize() !== s || s.normalize('NFC') !== s || s.normalize('NFD').normalize('NFC') !== s) bad.push(c) } bad.join()",
            "",
        ),
        ("'\\u00c5\\u00bd'.normalize('NFD').length + ',' + '\\u00bd'.normalize('NFKC').length", "3,3"),
    ]);
}

/// `length` de una vista tipada es un accesor heredado: lo que se guarda para leerlo deprisa
/// caduca al taparlo o cambiarlo.
#[test]
fn longitud_de_vistas_tipadas() {
    check(&[
        (
            "function len(x) { return x.length } const a = new Int8Array(3), b = new Int8Array(5); let r = []; for (let i = 0; i < 20; i++) r.push(len(a), len(b), len([1]), len('ab'), len({length: 9})); r.slice(-5).join()",
            "3,5,1,2,9",
        ),
        (
            "function len(x) { return x.length } const a = new Int8Array(3); for (let i = 0; i < 20; i++) len(a); Object.defineProperty(a, 'length', {value: 'mia', configurable: true}); const x = len(a); delete a.length; x + len(a)",
            "mia3",
        ),
        (
            "function len(x) { return x.length } const a = new Int8Array(3); for (let i = 0; i < 20; i++) len(a); Object.defineProperty(Int8Array.prototype, 'length', {get() { return 'proto' }, configurable: true}); const x = len(a); delete Int8Array.prototype.length; const y = len(a); const P = Object.getPrototypeOf(Int8Array.prototype); Object.defineProperty(P, 'length', {get() { return 'base' }}); [x, y, len(a)].join()",
            "proto,3,base",
        ),
        (
            "function len(x) { return x.length } const a = new Uint8Array(4); for (let i = 0; i < 20; i++) len(a); Object.setPrototypeOf(a, {length: 'otra'}); len(a)",
            "otra",
        ),
        (
            "function len(x) { return x.length } const b = new ArrayBuffer(8, {maxByteLength: 16}); const a = new Uint16Array(b); const r = []; for (let i = 0; i < 20; i++) len(a); r.push(len(a)); b.resize(16); r.push(len(a)); b.transfer(); r.push(len(a)); r.join()",
            "4,8,0",
        ),
    ]);
}

/// Las claves que `JSON.stringify` guarda de una llamada a la siguiente no sobreviven a lo que
/// cambia el objeto ni a una recoleccion.
#[test]
fn claves_de_stringify_entre_llamadas() {
    check(&[
        ("const o = {a: 1, b: 2}; JSON.stringify(o); JSON.stringify(o) + JSON.stringify({a: 3, b: 4})", "{\"a\":1,\"b\":2}{\"a\":3,\"b\":4}"),
        ("const o = {a: 1, b: 2}; JSON.stringify(o); delete o.a; o.c = 3; JSON.stringify(o)", "{\"b\":2,\"c\":3}"),
        ("const o = {a: 1, b: 2}; JSON.stringify(o); Object.defineProperty(o, 'a', {enumerable: false}); JSON.stringify(o)", "{\"b\":2}"),
        ("const o = {a: 1, b: 2}; JSON.stringify(o); Object.defineProperty(o, 'a', {get() { return 7 }}); JSON.stringify(o)", "{\"a\":7,\"b\":2}"),
        (
            "let bad = []; for (let i = 0; i < 3000; i++) { const o = {}; o['k' + i] = i; o['comun'] = [i]; const want = '{\"k' + i + '\":' + i + ',\"comun\":[' + i + ']}'; if (JSON.stringify(o) !== want) bad.push(i) } bad.length",
            "0",
        ),
        // Con las claves ya guardadas, borrarlas y recoger a media serializacion no las pierde.
        (
            "const make = () => ({primera: 1, segunda: 2}); JSON.stringify(make()); const o = make(); JSON.stringify(o, (k, v) => { if (k === 'primera') { delete o.segunda; delete o.primera; for (let i = 0; i < 20000; i++) ({basura: 'x' + i}) } return v })",
            "{\"primera\":1}",
        ),
    ]);
}

/// La linea y la columna de la pila salen bien con saltos cortos y largos entre instrucciones.
#[test]
fn posiciones_en_la_pila() {
    check(&[
        (
            "const gap = ' '.repeat(20000), many = 'z += 1;\\n'.repeat(500); const f = eval('(function f(n) { let z = 0;\\n' + many + gap + 'if (n) throw new Error(\"a\");\\n' + many + '\\n\\n' + gap + '  null.x; })'); const at = n => { try { f(n) } catch (e) { return e.stack.split('\\n')[1].match(/:(\\d+:\\d+)\\)$/)[1] } }; at(1) + ' ' + at(0)",
            "502:20014 1005:20008",
        ),
        ("const o = {m() { return new Error('b').stack.split('\\n')[1].trim().split(' (')[0] }}; o.m()", "at Object.m"),
        ("function C() { this.s = new Error().stack } new C().s.split('\\n')[1].trim().split(' (')[0]", "at new C"),
    ]);
}

/// `Object.values` y `entries` de un objeto corriente dan lo mismo que por el camino general.
#[test]
fn valores_y_entradas_de_un_objeto() {
    check(&[
        (
            "const s = Symbol(); const o = {b: 1, a: undefined, [s]: 2, c: null}; JSON.stringify([Object.values(o), Object.entries(o)])",
            "[[1,null,null],[[\"b\",1],[\"a\",null],[\"c\",null]]]",
        ),
        ("String(Object.entries({b: 1, 2: 'dos', a: 3, 1: 'uno'}))", "1,uno,2,dos,b,1,a,3"),
        (
            "const o = {a: 1}; Object.defineProperty(o, 'oculta', {value: 2}); Object.defineProperty(o, 'g', {get() { return 3 }, enumerable: true}); String(Object.values(o))",
            "1,3",
        ),
        ("const o = Object.freeze({a: 1, b: 2}); String(Object.values(o))", "1,2"),
        ("const o = {}; o.a = 1; o.b = 2; o.c = 3; delete o.b; String(Object.entries(o))", "a,1,c,3"),
        ("String(Object.values({}).length + Object.entries(Object.create({heredada: 1})).length)", "0"),
        (
            "const o = {}; for (let i = 0; i < 60; i++) o['p' + i] = {i}; let ok = true; for (let r = 0; r < 500; r++) { const e = Object.entries(o); ok = ok && e.length === 60 && e[59][0] === 'p59' && e[59][1].i === 59 } ok",
            "true",
        ),
    ]);
}

/// Desestructurar con nombres y resto: mismo orden de lecturas, mismos valores y mismos errores.
#[test]
fn desestructurar_con_resto() {
    check(&[
        (
            "const log = []; const o = new Proxy({a: 1, b: {c: 2}, d: 3, e: 4}, {get(t, k) { log.push(k); return t[k] }}); const {a, b: {c}, z = 5, ...r} = o; [a, c, z, JSON.stringify(r), log].join(' ')",
            "1 2 5 {\"d\":3,\"e\":4} a,b,z,d,e",
        ),
        ("const {length, 0: cero, ...r} = 'ab'; [length, cero, JSON.stringify(r)].join()", "2,a,{\"1\":\"b\"}"),
        ("let x = {}; ({a: x.y, ...x.resto} = {a: 1, b: 2}); [x.y, x.resto.b, 'a' in x.resto].join()", "1,2,false"),
        ("try { const {a, ...r} = null } catch (e) { e.message }", "Cannot destructure property 'a' of 'null' as it is null."),
        (
            "function f(o) { const {a, b = a, ...r} = o; return a + ':' + b + ':' + Object.keys(r) } let out = ''; for (let i = 0; i < 30; i++) out = f({a: i, q: 1}); out",
            "29:29:q",
        ),
    ]);
}

#[test]
fn llamadas_con_puntos_suspensivos() {
    check(&[
        ("const f = (a, ...r) => a + ':' + r.join('') + ':' + r.length; [f(...[1, 2, 3]), f(0, ...[]), f(...[])].join(' ')", "1:23:2 0::0 undefined::0"),
        ("function f(a) { return arguments.length + [...arguments].join('') + a } f(...[1, 2], 3)", "31231"),
        ("const o = {x: 'o', m(y) { return this.x + y }}; o.m(...[1]) + [o][0].m(...[2])", "o1o2"),
        ("function f() { return typeof this } function g() { 'use strict'; return typeof this } f(...[]) + ' ' + g(...[])", "object undefined"),
        ("Math.max(...[3, 9, 2], ...[]) + String.fromCharCode(...[104, 105]) + [].concat(...[[1], [2]]).join('')", "9hi12"),
        ("const a = [1]; a.push(...a, ...a); a.join('')", "111"),
        ("const b = ((x, y) => x + y).bind(null, 'a'); b(...['b']) + new Proxy((x) => x + 1, {})(...[1])", "ab2"),
        ("class C {} try { C(...[]) } catch (e) { e.name + ' ' + e.message.includes(\"without 'new'\") }", "TypeError true"),
        ("try { const n = 1; n(...[2]) } catch (e) { e.name }", "TypeError"),
        ("try { JSON.parse(...['{']) } catch (e) { e.name }", "SyntaxError"),
        ("function* g(...a) { yield* a } [...g(...[1, 2])].join() + [...g(...[])].length", "1,20"),
        (
            "function f() { return new Error().stack } function g() { return f(...[1]) } g().split('\\n').slice(1, 3).map(l => l.trim().split(' ')[1]).join()",
            "f,g",
        ),
        ("try { Math.max(...Array(2e6).fill(0)) } catch (e) { e.name }", "RangeError"),
        ("function r() { return r(...[]) } try { r() } catch (e) { e.name }", "RangeError"),
        ("function t(a) { throw a } let s = 0, k = 'k'; for (let i = 0; i < 3; i++) { try { t(...[i, 2]) } catch (e) { s += e } } s + k", "3k"),
        ("const id = x => x; function* g() { let a = id(...[1]); yield a; a += Math.min(...[2, 3]); yield a; yield id(...[a]) + 1 } [...g()].join()", "1,3,4"),
        ("const e = eval; let v = 0; e(...['v = 7']); v + [1, 2].reduce(...[(a, b) => a + b, 10])", "20"),
    ]);
}

/// La recursion con `...` es recursion entre funciones del script: no gasta reentradas del
/// interprete (un hilo que no dice su pila se queda en 200).
#[test]
fn la_recursion_con_puntos_suspensivos_no_reentra() {
    check(&[("function f(n) { return n ? 1 + f(...[n - 1]) : 0 } f(5000)", "5000")]);
}

#[test]
fn stringify_de_primitivos_dentro_de_objetos_y_arrays() {
    check(&[
        (
            "const v = [0, -0, 7, -12, 1.5, 1e21, 123456789012345680000, 1e-7, NaN, -Infinity, true, false, null, undefined, Symbol(), () => 1, 'a\"\\n\\ud800ñ']; JSON.stringify(v) + JSON.stringify({a: v[1], b: v[4], c: undefined, d: 'x', e: null, f: () => 1})",
            "[0,0,7,-12,1.5,1e+21,123456789012345680000,1e-7,null,null,true,false,null,null,null,null,\"a\\\"\\n\\ud800ñ\"]{\"a\":0,\"b\":1.5,\"d\":\"x\",\"e\":null}",
        ),
        ("JSON.stringify({a: [1, {b: 'c'}], d: undefined}, null, 1)", "{\n \"a\": [\n  1,\n  {\n   \"b\": \"c\"\n  }\n ]\n}"),
        ("JSON.stringify([1, 'a', {x: true}], (k, v) => typeof v === 'number' ? v + 1 : typeof v === 'string' ? v + v : v)", "[2,\"aa\",{\"x\":true}]"),
        (
            "Number.prototype.toJSON = String.prototype.toJSON = () => 'no'; JSON.stringify([1, 'a', {b: 2}]) + JSON.stringify([new Number(3)])",
            "[1,\"a\",{\"b\":2}][\"no\"]",
        ),
        ("try { JSON.stringify([1, 2n]) } catch (e) { e.name }", "TypeError"),
    ]);
}

/// `yield*` sobre un generador con su `next` de fabrica lo reanuda sin llamarlo: lo que se cede,
/// lo que se recibe, `return`, `throw`, un `next` cambiado y la pila son los de siempre.
#[test]
fn delegar_en_un_generador() {
    check(&[(
        "const log = []; \
             function* leaf() { const a = yield 1; log.push('a=' + a); try { const b = yield 2; log.push('b=' + b); } finally { log.push('finally') } return 'r' } \
             function* mid() { const x = yield* leaf(); log.push('x=' + x); } \
             let g = mid(); log.push(JSON.stringify([g.next('ignored'), g.next('A'), g.next('B'), g.next()])); \
             g = mid(); g.next(); log.push(JSON.stringify(g.return(9))); \
             g = mid(); g.next(); try { g.throw(new Error('boom')) } catch (e) { log.push(e.message) } \
             function* self() { yield* h } const h = self(); try { h.next() } catch (e) { log.push(e.name + ' ' + e.message) } \
             function* patched() { yield 'no' } const p = patched(); p.next = () => ({ value: 'propio', done: true }); function* d() { log.push(yield* p) } log.push([...d()].length); \
             const proto = Object.getPrototypeOf(function* () {}).prototype; const n = proto.next; \
             function* one() { yield 5; return 6 } const inner = one(); const it = { [Symbol.iterator]() { return { next: () => n.call(inner) } } }; \
             function* w() { log.push('w=' + (yield* it)) } log.push([...w()].join()); \
             function* thrower() { yield 1; throw new Error('en hoja') } function* up() { yield* thrower() } \
             try { const u = up(); u.next(); u.next() } catch (e) { log.push(e.stack.split('\\n').slice(0, 5).map(l => l.trim().replace(/ \\(?[^ ()]*:\\d+:\\d+\\)?$/, '')).join('/')) } \
             try { for (const v of up()) ; } catch (e) { log.push(e.stack.split('\\n').slice(0, 5).map(l => l.trim().replace(/ \\(?[^ ()]*:\\d+:\\d+\\)?$/, '')).join('/')) } \
             function* tree(d) { if (d) { yield* tree(d - 1); yield d; yield* tree(d - 1) } } log.push([...tree(3)].join('')); \
             let gg = (function* () { log.push('done ' + (yield* (function* () { return 'sin ceder' })())); })(); log.push(JSON.stringify(gg.next())); log.join(' | ')",
        "a=A | b=B | finally | x=r | [{\"value\":1,\"done\":false},{\"value\":2,\"done\":false},{\"done\":true},{\"done\":true}] | {\"value\":9,\"done\":true} | boom | TypeError Generator is already running | propio | 0 | w=6 | 5 | Error: en hoja/at thrower/at thrower.next (<anonymous>)/at up/at up.next (<anonymous>) | Error: en hoja/at thrower/at thrower.next (<anonymous>)/at up/at up.next (<anonymous>) | 1213121 | done sin ceder | {\"done\":true}",
    )]);
}

#[test]
fn delegar_en_un_generador_no_crea_resultados() {
    let mut rt = runtime();
    ev_in(
        &mut rt,
        "function* leaf() { for (let i = 0; i < 1000; i++) yield i } function* mid() { yield* leaf() } globalThis.f = () => { let s = 0; for (const v of mid()) s += v; return s }",
    );
    rt.collect_garbage();
    let before = rt.heap_stats().small_plain.0;
    assert_eq!(ev_in(&mut rt, "f()"), "499500");
    let made = rt.heap_stats().small_plain.0.saturating_sub(before);
    // Con un objeto resultado por valor serian mil mas.
    assert!(made < 100, "{made} objetos");
}

/// Lo buscado en la tabla de una funcion larga se guarda: vale para su sitio y para ninguno mas,
/// tampoco para otra funcion compilada despues de soltar aquella.
#[test]
fn posiciones_guardadas_de_funciones_largas() {
    let mut rt = runtime();
    let line = "+e.stack.split('\\n')[1].split(':').at(-2)";
    let body: String = (0..80).map(|i| format!("  if (n === {i}) throw new Error('x');\n")).collect();
    ev_in(&mut rt, &format!("function f(n) {{\n{body}}}\nglobalThis.at = (g, n) => {{ try {{ g(n) }} catch (e) {{ return {line} }} }};"));
    let want = "for (let r = 0; r < 3; r++) for (let n = 0; n < 80; n++) if (at(f, n) !== n + 2) bad.push(n); bad.join()";
    assert_eq!(ev_in(&mut rt, &format!("var bad = []; {want}")), "");
    // `new Function` pone dos lineas delante del cuerpo.
    for pad in 0..40 {
        let src = format!("const g = new Function('n', 'n = n;\\n'.repeat(40) + '\\n'.repeat({pad}) + 'throw new Error()'); at(g, 0)");
        assert_eq!(ev_in(&mut rt, &format!("{{ {src} }}")), (43 + pad).to_string());
        rt.collect_garbage();
    }
}

#[test]
fn una_copia_ampliada_no_dobla_sus_ranuras() {
    let mut rt = runtime();
    ev_in(
        &mut rt,
        "const o = {a: 1, b: 2, c: 3, d: 4, e: 5}; globalThis.make = n => { const list = []; for (let i = 0; i < n; i++) list.push({...o, f: i}); return list }",
    );
    ev_in(&mut rt, "globalThis.first = make(1)");
    rt.collect_garbage();
    let before = rt.heap_stats().slot_vectors.1;
    ev_in(&mut rt, "globalThis.kept = make(1000)");
    rt.collect_garbage();
    let used = rt.heap_stats().slot_vectors.1 - before;
    // Seis ranuras por copia; doblando al anadir la sexta serian diez.
    assert!(used < 1000 * 64, "{used} bytes");
    assert_eq!(ev_in(&mut rt, "const p = kept[999]; Object.keys(p).join('') + p.f + p.e"), "abcdef9995");
}

#[test]
fn copias_ampliadas_y_sobrescritas() {
    check(&[
        (
            "const o = {a: 1, b: 2, c: 3, d: 4, e: 5}; const r = []; for (let i = 0; i < 3; i++) { const p = {...o, f: i}, q = {...o, a: i}, s = {...o}; p.g = 1; q.g = 2; s.g = 3; r.push(Object.values(p).join(''), Object.values(q).join(''), Object.values(s).join('')) } r.slice(6).join()",
            "1234521,223452,123453",
        ),
        ("const o = {a: 1}; let p; for (let i = 0; i < 3; i++) p = {x: 0, ...o, y: i}; Object.entries(p).join(';')", "x,0;a,1;y,2"),
        ("let p; for (let i = 0; i < 3; i++) p = {...{}, y: i, ...{}}; Object.entries(p).join(';')", "y,2"),
    ]);
}

#[test]
fn assign_de_objetos_corrientes() {
    check(&[
        ("const a = Object.assign({}, {x: 1, y: 2}, {y: 3, z: 4}); Object.entries(a).join(';')", "x,1;y,3;z,4"),
        ("const o = {x: 1}; const c = Object.assign({}, o); c.x = 2; c.n = 3; o.x + ':' + Object.keys(o).join()", "1:x"),
        ("const o = {a: 1, b: 2}; Object.assign(o, o) === o && JSON.stringify(o)", "{\"a\":1,\"b\":2}"),
        (
            "const o = Object.defineProperty({a: 1}, 'h', {value: 2, enumerable: false}); const s = Symbol(); o[s] = 3; const c = Object.assign({}, o); [Object.keys(c).join(), 'h' in c, c[s]].join()",
            "a,false,3",
        ),
        (
            "const f = Object.freeze({a: 1}); const c = Object.assign({}, f); c.a = 2; [c.a, Object.getOwnPropertyDescriptor(c, 'a').configurable].join()",
            "2,true",
        ),
        // Lo que puede ejecutar codigo o fallar va por el camino general.
        (
            "const seen = []; Object.defineProperty(Object.prototype, 'k', {set(v) { seen.push(v) }, configurable: true}); const c = Object.assign({}, {j: 1, k: 2}); const d = Object.assign({z: 0}, {k: 3}); [seen.join(''), Object.keys(c).join(), Object.keys(d).join()].join('|')",
            "23|j|z",
        ),
        (
            "Object.defineProperty(Object.prototype, 'ro', {value: 1, configurable: true}); let r; try { Object.assign({}, {a: 1, ro: 2}); r = 'sin error' } catch (e) { r = e.constructor.name } r",
            "TypeError",
        ),
        (
            "let r; const t = Object.defineProperty({}, 'a', {value: 1}); try { Object.assign(t, {b: 2, a: 3}) } catch (e) { r = e.constructor.name } r + t.b",
            "TypeError2",
        ),
        ("let n = 0; const t = {set a(v) { n = v }}; Object.assign(t, {a: 7}); n", "7"),
        ("let r; try { Object.assign(Object.preventExtensions({}), {a: 1}) } catch (e) { r = e.constructor.name } r", "TypeError"),
        (
            "const src = JSON.parse('{\"__proto__\": {\"q\": 1}, \"a\": 2}'); const c = Object.assign({}, src); [Object.keys(c).join(), c.q, Object.getPrototypeOf(c) !== Object.prototype].join()",
            "a,1,true",
        ),
        (
            "class A { #p = 1; y = 2; static has(o) { return #p in o } } const c = Object.assign({}, new A()); [A.has(c), Reflect.ownKeys(c).join()].join()",
            "false,y",
        ),
        ("const c = Object.assign(Object.create(null), {a: 1}); c.a + String(Object.getPrototypeOf(c))", "1null"),
        ("let n = 0; const src = {get a() { n++; return 4 }}; Object.assign({}, src).a + n", "5"),
        // Un objeto del que depende una cache de prototipo.
        (
            "const base = Object.assign({}, {m: 1}); const kid = Object.create(base); const read = () => kid.m + (kid.z || 0); let r = ''; for (let i = 0; i < 3; i++) r += read(); Object.assign(base, {m: 5, z: 1}); r + read()",
            "1116",
        ),
    ]);
}

#[test]
fn assign_en_un_objeto_vacio_comparte_la_forma() {
    let mut rt = runtime();
    ev_in(
        &mut rt,
        "globalThis.o = {a: 1, b: 2, c: 3, d: 4, e: 5}; globalThis.make = () => { const list = []; for (let i = 0; i < 1000; i++) list.push(Object.assign({}, o)); return list }",
    );
    rt.collect_garbage();
    let before = rt.heap_stats().slot_vectors.1;
    ev_in(&mut rt, "globalThis.kept = make()");
    rt.collect_garbage();
    let used = rt.heap_stats().slot_vectors.1 - before;
    // Cinco ranuras justas; anadiendo una a una quedaban ocho.
    assert!(used < 1000 * 48, "{used} bytes");
}

#[test]
fn objetos_arguments_y_sus_copias() {
    check(&[
        // El segundo y los siguientes nacen con la forma guardada del primero.
        (
            "function f() { return arguments } const d = o => Reflect.ownKeys(o).map(k => { const p = Object.getOwnPropertyDescriptor(o, k); return String(k) + +p.writable + +p.enumerable + +p.configurable }).join(); const a = d(f(1)), b = d(f(1)); (a === b) + ' ' + b",
            "true 0111,length101,callee101,Symbol(Symbol.iterator)101",
        ),
        (
            "function f() { return arguments } const x = f(), y = f(1, 2); x.length = 9; [x.length, y.length, y.callee === f, typeof y[Symbol.iterator]].join()",
            "9,2,true,function",
        ),
        (
            "function s() { 'use strict'; return arguments } let r = []; for (const a of [s(1), s(2)]) { try { a.callee; r.push('sin error') } catch (e) { r.push(e.constructor.name + a[0] + Object.keys(a).join('')) } } r.join()",
            "TypeError10,TypeError20",
        ),
        ("function f(a, b) { a = 9; arguments[1] = 8; return [].slice.call(arguments).join() + b } f(1, 2, 3)", "9,8,38"),
        ("function f(a) { 'use strict'; a = 9; return Array.prototype.slice.call(arguments, 0, 1).join() } f(1)", "1"),
        ("function f(a) { delete arguments[0]; const r = [].slice.call(arguments); return [r.length, 0 in r, r[1]].join() } f(1, 2)", "2,false,2"),
        ("function f() { delete arguments[0]; Object.prototype[0] = 'p'; return [].slice.call(arguments).join() } f(1, 2)", "p,2"),
        ("function f() { Object.defineProperty(arguments, 1, {get: () => 'g'}); return [].slice.call(arguments, -2).join() } f(1, 2, 3)", "g,3"),
        ("function f(a) { Object.defineProperty(arguments, 0, {value: 5}); return [[].slice.call(arguments).join(), a].join('|') } f(1)", "5|5"),
        ("function f() { arguments.length = 4; const r = [].slice.call(arguments); return [r.length, 3 in r].join() } f(1, 2)", "4,false"),
        ("function f() { return [].slice.call(arguments, 5).length + [].slice.call(arguments, 1, -1).join('') } f(1, 2, 3, 4)", "023"),
    ]);
}

#[test]
fn filtrar_con_boolean() {
    check(&[
        ("[0, 1, '', 'a', null, NaN, undefined, false, -0, 0n, 2n, [], {}].filter(Boolean).join('|')", "1|a|2||[object Object]"),
        ("[, 1, , 2].filter(Boolean).join() + [0, 0].some(Boolean) + [1, 'a'].every(Boolean) + [1, 0].every(Boolean)", "1,2falsetruefalse"),
        ("Array.prototype[1] = 'p'; [0, , 2].filter(Boolean).join()", "p,2"),
        ("Array.prototype.filter.call({length: 3, 0: 'x', 2: 'y'}, Boolean).join() + new Uint8Array([0, 3, 0, 4]).filter(Boolean)", "x,y3,4"),
        ("class M extends Array {} const r = M.from([0, 1, 2]).filter(Boolean); [r instanceof M, r.length, r.join('')].join()", "true,2,12"),
        // La especie puede dar un array con elementos, congelado o el propio `Array.prototype`.
        ("const a = [1, 0, 2]; a.constructor = {[Symbol.species]: function () { return [7, 8, 9, 10] }}; a.filter(Boolean).join()", "1,2,9,10"),
        (
            "const a = [1]; a.constructor = {[Symbol.species]: function () { return Object.preventExtensions([]) }}; let r; try { a.filter(Boolean) } catch (e) { r = e.constructor.name } r",
            "TypeError",
        ),
        (
            "const a = [3]; a.constructor = {[Symbol.species]: function () { return Array.prototype }}; a.filter(Boolean); [].concat([, 1]).join() + Array.prototype.length",
            "3,11",
        ),
        ("let n = 0; const b = v => { n++; return v }; [1, 0, 1].filter(b).length + n", "5"),
    ]);
}

#[test]
fn map_y_set_desde_un_iterable() {
    check(&[
        ("[...new Set([3, 1, 3, 'a', 'a', NaN, NaN, -0, 0])].join()", "3,1,a,NaN,0"),
        ("Object.is([...new Set([-0])][0], 0) + String(Object.is([...new Map([[-0, 1]]).keys()][0], 0))", "truetrue"),
        ("const m = new Map([['a', 1], ['b', 2], ['a', 3]]); [...m].join(';') + new Map(Object.entries({x: 1})).get('x')", "a,3;b,21"),
        // Un `add` o `set` propio se llama como siempre.
        (
            "let n = 0; const add = Set.prototype.add; Set.prototype.add = function (v) { n++; return add.call(this, v * 2) }; const s = new Set([1, 2]); Set.prototype.add = add; n + [...s].join()",
            "22,4",
        ),
        ("class S extends Set { add(v) { return super.add('k' + v) } } [...new S([1, 2])].join()", "k1,k2"),
        ("Set.prototype.add = Map.prototype.set; let r; try { new Set([1]) } catch (e) { r = e.constructor.name } r", "TypeError"),
        (
            "let closed = 0; const it = {[Symbol.iterator]() { return {next: () => ({value: 1, done: false}), return: () => (closed++, {})} }}; try { new Map(it) } catch (e) {} closed",
            "1",
        ),
        ("const s = new Set(new Set([1, 2])); const m = new Map(new Map([[1, 2]])); s.size + m.get(1)", "4"),
    ]);
}

#[test]
fn stringify_sin_replacer_no_crea_envoltorios() {
    let mut rt = runtime();
    ev_in(&mut rt, "globalThis.f = () => { let n = 0; for (let i = 0; i < 1000; i++) n += JSON.stringify(i).length; return n }");
    rt.collect_garbage();
    let before = rt.heap_stats().small_plain.0;
    assert_eq!(ev_in(&mut rt, "f()"), "2890");
    let made = rt.heap_stats().small_plain.0.saturating_sub(before);
    // Con el envoltorio de cada llamada serian mil mas.
    assert!(made < 100, "{made} objetos");
}

#[test]
fn json_reutiliza_sus_pilas_entre_llamadas() {
    check(&[
        (
            "JSON.stringify(1) + JSON.stringify('a') + JSON.stringify(undefined) + JSON.stringify(() => 1) + JSON.stringify(null)",
            "1\"a\"undefinedundefinednull",
        ),
        ("JSON.stringify({toJSON(k) { return [k, this.v] }, v: 2})", "[\"\",2]"),
        (
            "let seen; JSON.stringify(5, function (k, v) { seen = [k, this[k], Object.getPrototypeOf(this) === Object.prototype].join(); return v }); seen",
            ",5,true",
        ),
        (
            "const o = {a: {toJSON: () => JSON.stringify({b: [1, {c: 2}]})}, d: [3]}; JSON.stringify(o) + JSON.stringify(o)",
            "{\"a\":\"{\\\"b\\\":[1,{\\\"c\\\":2}]}\",\"d\":[3]}{\"a\":\"{\\\"b\\\":[1,{\\\"c\\\":2}]}\",\"d\":[3]}",
        ),
        (
            "const bad = {x: {toJSON() { throw 1 }}}; try { JSON.stringify([bad]) } catch (e) {} const c = {k: []}; c.k.push(c); let r; try { JSON.stringify(c) } catch (e) { r = e.message.split('\\n').slice(1).join('/') } r",
            "    --> starting at object with constructor 'Object'/    |     property 'k' -> object with constructor 'Array'/    --- index 0 closes the circle",
        ),
        (
            "try { JSON.parse('[{\"a\":[1,') } catch (e) {} JSON.stringify([JSON.parse('[{\"a\":1},{\"a\":2}]'), JSON.parse('{\"b\":{\"c\":[[]]}}')])",
            "[[{\"a\":1},{\"a\":2}],{\"b\":{\"c\":[[]]}}]",
        ),
        // Muy anidado y despues poco.
        ("const deep = '['.repeat(100) + ']'.repeat(100); JSON.stringify(JSON.parse(deep)) === deep && JSON.stringify(JSON.parse('{\"z\":1}'))", "{\"z\":1}"),
        // Mas de una forma en la misma llamada, y una forma que se repite despues de otra.
        ("JSON.stringify([{a: 1}, {b: 2}, {a: 3}, {c: 4}, {b: 5}])", "[{\"a\":1},{\"b\":2},{\"a\":3},{\"c\":4},{\"b\":5}]"),
    ]);
}

#[test]
fn los_campos_de_clase_no_reentran() {
    // En un hilo que no dice su pila caben 200 reentradas: cada `new` desde un campo gastaba una.
    assert_eq!(ev("let d = 1000, n = 0; class A { next = (n++, d-- > 0 ? new A() : null) } new A(); n"), "1001");
}

#[test]
fn campos_de_clase_y_super() {
    check(&[
        (
            "const log = []; class A { a = log.push('a'); constructor() { log.push('A') } } class B extends A { b = log.push('b', new.target); c = () => this.a; d = this.c(); constructor() { log.push('antes'); super(); log.push('B') } } const x = new B(); [log.join(), x.d, x.c()].join('|')",
            "antes,a,A,b,,B|2|2",
        ),
        (
            "class A { x = (() => { throw new Error('campo') })() } let r = ''; for (let i = 0; i < 3; i++) { try { new A() } catch (e) { r += e.message } } r",
            "campocampocampo",
        ),
        ("class A { #m() { return 1 } y = this.#m(); #z = 2; get z() { return this.#z } } const a = new A(); a.y + a.z", "3"),
        (
            "class P { get v() { return this.k } who() { return this.k + '!' } } class C extends P { k = 'c'; get v() { return super.v } who() { return super.who() + super['who']() } } const c = new C(); [c.v, c.who()].join()",
            "c,c!c!",
        ),
        ("const o = {__proto__: {a: 1}, f() { return super.a + super[0] + super.nada }}; o.f()", "NaN"),
        ("const o = {f() { return super.x } }; Object.setPrototypeOf(o, null); let r; try { o.f() } catch (e) { r = e.constructor.name } r", "TypeError"),
        ("class S { static [Symbol.for('s')]() { return 1 } } class T extends S { static f() { return super[Symbol.for('s')]() } } T.f()", "1"),
    ]);
}

/// Cadena y entero se unen en una sola cadena: igual que pasando el numero a texto antes.
#[test]
fn cadena_y_numero_seguidos() {
    check(&[
        ("const f = (s, n) => s + n + '|' + (n + s); f('k', 7) + f('k', -7) + f('k', -0) + f('k', 255) + f('k', 256)", "k7|7kk-7|-7kk0|0kk255|255kk256|256k"),
        (
            "const f = (s, n) => s + n; [f('k', 1.5), f('k', NaN), f('k', -Infinity), f('k', 1e21), f('k', 2 ** 53), f('k', 2 ** 63), f('k', 1e15)].join()",
            "k1.5,kNaN,k-Infinity,k1e+21,k9007199254740992,k9223372036854776000,k1000000000000000",
        ),
        ("const f = (s, n) => s + n; f('', 1000) + f('ñ', 1000) + f('€', 1000) + (1000 + 'é')", "1000ñ1000€10001000é"),
        (
            "const f = (s, n) => s + n; const a = 'abcdefghijklmnopqr'; [f(a, 1234), f(a, 12345), f(a, -123), f(a, -1234)].map(x => x + ':' + x.length).join()",
            "abcdefghijklmnopqr1234:22,abcdefghijklmnopqr12345:23,abcdefghijklmnopqr-123:22,abcdefghijklmnopqr-1234:23",
        ),
        // Una cadena larga es un rope pendiente.
        ("let s = 'x'.repeat(600) + 'y'.repeat(600); s = s + 5; [s.length, s.slice(-3)].join()", "1201,yy5"),
        (
            "const m = new Map(); for (let i = 0; i < 3000; i++) { const k = 'k' + i % 700; m.set(k, (m.get(k) || 0) + 1) } [m.size, m.get('k0'), m.get('k' + 699)].join()",
            "700,5,4",
        ),
    ]);
}

/// `JSON.parse` se compila para texto estrecho y ancho, y adivina la clave siguiente: en los dos
/// sale lo mismo, tambien cuando la adivinada no es la del texto.
#[test]
fn json_estrecho_y_ancho() {
    let cases = [
        r#"[{"id":1,"name":"a"},{"id":2,"name":"b"},{"id":3,"nam":"c"},{"id":4,"names":"d"},{"ix":5,"name":"e"}]"#,
        r#"[{"ab":1},{"a\u0062":2},{"a\\b":3},{"a\\b":4},{"a\"":5},{"a\"":6},{"":7},{"":8},{"é":9},{"é":10}]"#,
        r#"[0,-0,7,-7,123456789012345,1234567890123456,1.5,-2.5e-3,1E+2,"",true,false,null,[[],{}],"x\ny","ñ"]"#,
    ];
    for text in cases {
        // Con una cadena ancha delante, todo el texto es de 16 bits.
        let src = format!(
            "const t = String.raw`{text}`; const w = '[\"€\",' + t + ']'; const a = JSON.stringify(JSON.parse(t)); \
             [a === JSON.stringify(JSON.parse(w)[1]), a === JSON.stringify(JSON.parse(t, (k, v) => v)), a === JSON.stringify(JSON.parse(w, function (k, v, c) {{ return v }})[1])].join()"
        );
        assert_eq!(ev(&src), "true,true,true", "{text}");
    }
    check(&[
        // Una clave anterior con un caracter que en el texto tendria que ir escapado no vale sin escapar.
        (
            r#"const bad = ['[{"a\\\\b":1},{"a\\b":2}]', '[{"a\\nb":1},{"a\nb":2}]']; bad.map(t => { try { return Object.keys(JSON.parse(t)[1]).join().length } catch (e) { return e.name } }).join()"#,
            "2,SyntaxError",
        ),
        (r#"try { JSON.parse('["€", "a' + String.fromCharCode(1) + '"]') } catch (e) { e.name }"#, "SyntaxError"),
        (r#"try { JSON.parse('"ab') } catch (e) { e.message }"#, "Unterminated string in JSON at position 3 (line 1 column 4)"),
        (r#"JSON.parse('["€", -12.5e1]')[1]"#, "-125"),
    ]);
}

#[test]
fn json_stringify_de_numeros_y_claves() {
    check(&[
        (
            "JSON.stringify([0, -0, 5, -5, 255, 256, 999999999999999, -999999999999999, 1e15, 2 ** 63, 0.5, -1.25, 1e21, NaN, -Infinity])",
            "[0,0,5,-5,255,256,999999999999999,-999999999999999,1000000000000000,9223372036854776000,0.5,-1.25,1e+21,null,null]",
        ),
        ("JSON.stringify([-12, '€', 34])", "[-12,\"€\",34]"),
        (r#"const o = {'a"b': 1, 'é': undefined, '€': -2}; JSON.stringify([o, o])"#, r#"[{"a\"b":1,"€":-2},{"a\"b":1,"€":-2}]"#),
        ("JSON.stringify([{a: 1, b: () => 0, c: 2}], null, 1)", "[\n {\n  \"a\": 1,\n  \"c\": 2\n }\n]"),
    ]);
}

/// `join` anade las cadenas del array sin copiarlas antes; huecos, prototipos y demas, como siempre.
#[test]
fn join_de_cadenas_y_de_lo_demas() {
    check(&[
        ("const long = 'x'.repeat(600) + 'y'.repeat(600); ['a', long, '€', , null, undefined, 3, ''].join('-').length", "1210"),
        ("Array.prototype[1] = 'p'; const r = ['a', , 'c'].join(); delete Array.prototype[1]; r", "a,p,c"),
        ("const a = ['a', 'b', 'c']; Object.defineProperty(a, 1, {get() { a[2] = 'z'; return 'g' }}); a.join('')", "agz"),
        ("const a = [{toString() { a[1] = 'n'; return 'o' }}, 'v']; a.join()", "o,n"),
        ("Array.prototype.join.call({length: 3, 0: 'a', 2: 'c'}, '+')", "a++c"),
        ("['a b  c'.split(' ').join('|'), 'abc'.split('c').join('|')].join()", "a|b||c,ab|"),
    ]);
}
