//! Caminos rapidos del interprete: hacen lo mismo que el general, y ahorran lo que dicen.
#![forbid(unsafe_code)]

mod common;
use common::{check, ev_in, runtime};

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
