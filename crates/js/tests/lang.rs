//! Semantica del lenguaje: expresiones, ambitos, funciones, clases, control de flujo.
#![forbid(unsafe_code)]

mod common;
use common::check;

#[test]
fn expresiones() {
    check(&[
        ("1 + 2 * 3", "7"),
        ("'a' + 1 + 2", "a12"),
        ("1 + 2 + 'a'", "3a"),
        ("7 % 3 + 2 ** 10", "1025"),
        ("-7 % 3", "-1"),
        ("5 / 2 | 0", "2"),
        ("1 << 31", "-2147483648"),
        ("-1 >>> 0", "4294967295"),
        ("0.1 + 0.2", "0.30000000000000004"),
        ("1 / 0", "Infinity"),
        ("typeof null + typeof undefined + typeof 1 + typeof 'a' + typeof {} + typeof (() => 1)", "objectundefinednumberstringobjectfunction"),
        ("null ?? 'x'", "x"),
        ("0 || 'y'", "y"),
        ("0 ?? 'y'", "0"),
        ("1 && 2", "2"),
        ("var a = 1; a += 2; a *= 3; a", "9"),
        ("var a = null; a ??= 5; a ||= 6; a &&= 7; a", "7"),
        ("var i = 1; i++ + ++i", "4"),
        ("1 < 2 == true", "true"),
        ("'2' > '12'", "true"),
        ("2 > '12'", "false"),
        ("null == undefined", "true"),
        ("null === undefined", "false"),
        ("NaN == NaN", "false"),
        ("'1' == 1", "true"),
        ("[1,2] + ''", "1,2"),
        ("({}) + ''", "[object Object]"),
        ("void 0", "undefined"),
        ("(1, 2, 3)", "3"),
        ("true ? 'a' : 'b'", "a"),
        ("var o = {a: {b: 1}}; o?.a?.b + '' + o?.x?.y", "1undefined"),
        ("var o = null; o?.[1]", "undefined"),
        ("var f; f?.()", "undefined"),
        ("`a${1 + 1}b${'c'}`", "a2bc"),
        ("var t = (s, ...v) => s.raw.join('|') + v.join(','); t`x${1}y\\n${2}`", "x|y\\n|1,2"),
        ("10n ** 20n + ''", "100000000000000000000"),
        ("typeof 1n", "bigint"),
        ("5n / 2n + ''", "2"),
        ("delete ({a: 1}).a", "true"),
        ("'b' in {b: 1}", "true"),
        ("[] instanceof Array", "true"),
    ]);
}

/// Caminos rapidos de numeros: resto entero (signo del dividendo, -0, limites de 2^53),
/// `toString` de enteros en otra base y digitos minimos de un double sin reservas.
#[test]
fn numeros_por_el_camino_rapido() {
    check(&[
        ("Object.is(-6 % 3, -0) && Object.is(-0 % 5, -0) && Object.is(6 % -3, 0)", "true"),
        ("[-7 % 2, 7 % -2, 5.5 % 2, 9007199254740992 % 3, -9007199254740992 % 7]", "-1,1,1.5,2,-4"),
        // Resto con divisor constante sobre variables (el camino rapido de enteros y sus bordes).
        (
            "function m(x) { return [x % 3, x % -3, x % 1, x % 0].map(r => Object.is(r, -0) ? '-0' : String(r)).join(' ') } [0, -0, 7, -7, 2 ** 31 - 1, 2 ** 31, 7.5, NaN, Infinity].map(m).join('|')",
            "0 0 0 NaN|-0 -0 -0 NaN|1 1 0 NaN|-1 -1 -0 NaN|1 1 0 NaN|2 2 0 NaN|1.5 1.5 0.5 NaN|NaN NaN NaN NaN|NaN NaN NaN NaN",
        ),
        ("[5 % 0, Infinity % 2, 2 % Infinity, -2 % -Infinity, 1e300 % 7]", "NaN,NaN,2,-2,1"),
        ("let s = 0; for (let i = -50; i < 50; i++) s += i % 7 + (i * 3) % -4; s", "-3"),
        ("[(255).toString(16), (-255).toString(2), (35).toString(36), (-0).toString(2), (0.5).toString(2)]", "ff,-11111111,z,0,0.1"),
        ("[(9007199254740991).toString(36), (-9007199254740991).toString(2).length, (2 ** 60).toString(16)]", "2gosa7pa2gv,54,1000000000000000"),
        (
            "[1 / 3, 1e21, 123e-20, -1.5e-7, 5e-324, 1.7976931348623157e308, -0.000001].join()",
            "0.3333333333333333,1e+21,1.23e-18,-1.5e-7,5e-324,1.7976931348623157e+308,-0.000001",
        ),
        ("(1 / 3).toExponential() + ' ' + JSON.stringify([0.1, -2.5e30, 1e-7])", "3.333333333333333e-1 [0.1,-2.5e+30,1e-7]"),
    ]);
}

/// Objetos nuevos por el cache (escritura que anade, campo de clase) tras muchas recolecciones
/// menores, y `prototype` del constructor por el camino rapido y el general.
#[test]
fn objetos_nuevos_por_el_cache() {
    check(&[
        ("let s = 0; for (let i = 0; i < 200000; i++) { const o = {}; o.a = i; o.b = i + 1; s += o.b - o.a } s", "200000"),
        ("class C { x = 1; y = 2 } let s = 0; for (let i = 0; i < 100000; i++) { const c = new C(); c.z = i; s += c.x + c.y + (c.z === i) } s", "400000"),
        ("function F() {} F.prototype = 5; Object.getPrototypeOf(new F()) === Object.prototype", "true"),
        ("function G() { this.w = 2 } G.prototype = { z: 1 }; const g = new G(); g.z + g.w", "3"),
        ("class A {} const B = A.bind(); Object.getPrototypeOf(new B()) === A.prototype", "true"),
    ]);
}

/// Un double justo en medio de dos candidatos igual de cortos se escribe con el par, como Chrome
/// (comprobado en Chrome 159: 1658206780088562.2 por String, JSON y toString); la biblioteca
/// estandar de Rust da ...562.3.
#[test]
fn empate_de_digitos_al_par_como_chrome() {
    check(&[(
        "const x = new Float64Array(new BigUint64Array([0x43179085685d83c9n]).buffer)[0]; [String(x), JSON.stringify([x]), x.toString(), '' + -x].join('|')",
        "1658206780088562.2|[1658206780088562.2]|1658206780088562.2|-1658206780088562.2",
    )]);
}

/// Texto de los numeros (escrito en la pila) en sus formas mas largas, por String, por la
/// concatenacion y por JSON.
#[test]
fn texto_de_numeros_en_sus_formas_largas() {
    let nums = "[0.1 + 0.2, -1.2345678901234567e-308, -0.0000012345678901234567, 1.2345678901234568e20, -1e21, 5e-324, -0, 2 ** 53, -(2 ** 60), 1 / 3, -Infinity, NaN, 1e-7, 123.456]";
    let want = "0.30000000000000004|-1.2345678901234567e-308|-0.0000012345678901234567|123456789012345680000|-1e+21|5e-324|0|9007199254740992|-1152921504606847000|0.3333333333333333|-Infinity|NaN|1e-7|123.456";
    check(&[
        (&format!("{nums}.map(String).join('|')"), want),
        (&format!("{nums}.map(x => '' + x).join('|')"), want),
        (
            &format!("JSON.stringify({nums})"),
            "[0.30000000000000004,-1.2345678901234567e-308,-0.0000012345678901234567,123456789012345680000,-1e+21,5e-324,0,9007199254740992,-1152921504606847000,0.3333333333333333,null,null,1e-7,123.456]",
        ),
    ]);
}

/// Callbacks llamados desde codigo nativo por el camino preparado (map, filter, reduce, find,
/// sort, typed arrays, Array.from): funciones que no lo admiten, excepciones, recursion sin
/// fin, una funcion de compilacion aplazada, y todo tambien con el recolector en estres.
/// Las funciones sin capturas comparten sus datos internos: cada closure sigue siendo un objeto
/// propio, y un `home` (metodos con `super`) o una clase no se comparten.
#[test]
fn closures_sin_capturas_independientes() {
    let src = "var out = [];
        function mk() { return x => x + 1; }
        const f1 = mk(), f2 = mk();
        f1.extra = 5;
        out.push([f1 === f2, f2.extra, f1(1), f2(2), f1.name, f2.length].join());
        function mkf() { return function (a, b) { return 7; }; }
        const g1 = mkf(), g2 = mkf();
        out.push([g1.prototype === g2.prototype, g1(), g2(), g1.length].join());
        function obj(p) { return { __proto__: p, m() { return super.v; } }; }
        const os = [];
        for (let i = 0; i < 70; i++) os.push(obj({ v: i }));
        out.push(os.map(o => o.m()).join().length + ':' + os[3].m() + ':' + os[69].m());
        const a = obj({ v: 'a' }), b = obj({ v: 'b' });
        out.push(a.m() + b.m() + a.m());
        function cls(base) { return class extends base { m() { return super.m() + '!'; } }; }
        const C1 = cls(class { m() { return 1; } }), C2 = cls(class { m() { return 2; } });
        out.push(new C1().m() + new C2().m() + new C1().m());
        out.push(String(C1 === C2));
        const vs = [];
        for (let i = 0; i < 200; i++) { const h = mk(); h.i = i; vs.push(h); }
        out.push(vs.reduce((s, h) => s + h.i + h(0), 0));
        out.join('|')";
    for stress in [false, true] {
        let mut rt = common::runtime();
        rt.set_gc_stress(stress);
        assert_eq!(common::ev_in(&mut rt, src), "false,,2,3,,1|false,7,7,2|199:3:69|aba|1!2!1!|false|20100", "estres: {stress}");
    }
}

/// Recursion a traves de callbacks nativos (`map` que llama a JS que vuelve a llamar a `map`):
/// corta el limite de reentradas nativas con un RangeError, mucho antes que el de marcos JS. En
/// un hilo con pila amplia: sin ese limite, el de marcos lo pararia igual y el fallo se lee.
#[test]
fn recursion_por_callbacks_nativos() {
    let h = std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(|| {
            let mut rt = sillar_js::Runtime::new(sillar_js::Limits { native_depth: 40, call_depth: 3000, ..sillar_js::Limits::default() });
            common::ev_in(&mut rt, "var d = 0; function r(n) { d = n; return [n].map(x => r(x + 1)) } try { r(0) } catch (e) { e.name + ':' + d }")
        })
        .unwrap();
    let out = h.join().unwrap();
    let (name, depth) = out.split_once(':').unwrap();
    assert_eq!(name, "RangeError");
    let depth: u32 = depth.parse().unwrap();
    assert!((30..=40).contains(&depth), "profundidad {depth}: no la ha cortado el limite nativo");
}

/// Un bucle nativo que solo llama a callbacks cortos (sin llamadas ni bucles dentro) tambien
/// atiende una interrupcion.
#[test]
fn callbacks_nativos_atienden_la_interrupcion() {
    let mut rt = sillar_js::Runtime::new(sillar_js::Limits::default());
    rt.register_function("corta", 0, |rt, _| {
        rt.interrupt_handle().interrupt();
        Ok(sillar_js::Value::UNDEFINED)
    });
    let e = rt.eval("var n = 0; const a = new Array(200000).fill(1); a[10] = 0; a.forEach(x => { n++; if (x === 0) corta() })", "t.js").unwrap_err();
    assert_eq!(e.kind, sillar_js::ErrorKind::Interrupted);
    rt.interrupt_handle().clear();
    let n: f64 = common::ev_in(&mut rt, "n").parse().unwrap();
    assert!(n < 20_000.0, "{n} callbacks despues de pedir la interrupcion");
}

/// El plazo que se le pone al hilo corta lo que corra en el aunque lo capture, y sigue cortando
/// hasta que se retira; los runtimes de otro hilo no lo notan.
#[test]
fn el_plazo_del_hilo_corta_lo_que_corre_hasta_retirarlo() {
    use sillar_js::{Cutoff, ErrorKind, Limits, Runtime};
    let cutoff = Cutoff::default();
    cutoff.govern_this_thread();
    let mut rt = Runtime::new(Limits::default());
    // Se pone desde otro hilo, con el script ya en marcha o a punto.
    let other = cutoff.clone();
    let asks = std::thread::spawn(move || other.cut_after(std::time::Duration::from_millis(20)));
    let e = rt.eval("for (;;) { try { for (;;) {} } catch (e) {} }", "t.js").unwrap_err();
    assert_eq!(e.kind, ErrorKind::Interrupted);
    asks.join().unwrap();
    // Sigue puesto: lo siguiente largo tampoco corre. Los demas hilos, si.
    let e = rt.eval("for (let i = 0; i < 1e6; i++) {}", "t.js").unwrap_err();
    assert_eq!(e.kind, ErrorKind::Interrupted);
    // Una expresion que retrocede sin fin tampoco, aunque el script haga una sola vuelta.
    let e = rt.eval("try { /^(a+)+$/.test('a'.repeat(40) + 'b') } catch (e) {}", "t.js").unwrap_err();
    assert_eq!(e.kind, ErrorKind::Interrupted);
    std::thread::spawn(|| {
        let mut rt = Runtime::new(Limits::default());
        rt.eval("for (let i = 0; i < 1e5; i++) {}", "t.js").unwrap();
    })
    .join()
    .unwrap();
    assert!(cutoff.disarm(), "corto algo");
    rt.eval("for (let i = 0; i < 1e6; i++) {}", "t.js").unwrap();
    // Un plazo que no llego a cumplirse no corta ni deja rastro.
    cutoff.cut_after(std::time::Duration::from_secs(3600));
    rt.eval("for (let i = 0; i < 1e5; i++) {}", "t.js").unwrap();
    assert!(!cutoff.disarm(), "no corto nada");
}

/// Los argumentos de cada callback se quitan de la pila al volver: muchas llamadas seguidas no
/// la agotan.
#[test]
fn callbacks_nativos_no_dejan_restos_en_la_pila() {
    let mut rt = sillar_js::Runtime::new(sillar_js::Limits { stack_values: 20_000, ..sillar_js::Limits::default() });
    assert_eq!(
        common::ev_in(
            &mut rt,
            "let s = 0; const a = new Array(50000).fill(2); a.forEach(x => { s += x }); a.map(x => x + 1).filter(x => x > 2).length + ':' + s"
        ),
        "50000:100000"
    );
}

/// `new` toma el `prototype` de cada constructor aunque se alternen constructores de formas
/// distintas, de la misma forma con otro prototipo, de diccionario o con `prototype` accesor.
/// Llamadas anidadas por todos los caminos (corriente, `new`, accesor, resto de argumentos,
/// excepcion capturada a media pila): cada marco vuelve con su propio codigo y sus variables.
#[test]
fn cada_marco_vuelve_a_su_codigo() {
    let src = "class P { constructor(n) { this.n = n; this.v = n > 0 ? hoja(n - 1) : 0 } get doble() { return medio(this.n) * 2 } }
        function hoja(n) { const a = 'h' + n; return n % 4 == 0 ? new P(n).v + a.length : n % 4 == 1 ? { get g() { return medio(n) } }.g : n % 4 == 2 ? resto(n, 1, 2) : salta(n) }
        function medio(n) { let m = n * 3; return n > 0 ? hoja(n - 1) + m : m }
        function resto(n, ...xs) { const r = xs.length; return hoja(n - 1) + r }
        function salta(n) { try { if (n > 2) throw n; return hoja(n - 1) } catch (e) { return hoja(e - 1) + 100 } }
        let out = []; for (let i = 0; i < 12; i++) out.push(hoja(i) + new P(i % 3).doble); out.join()";
    for stress in [false, true] {
        let mut rt = common::runtime();
        rt.set_gc_stress(stress);
        assert_eq!(common::ev_in(&mut rt, src), "2,15,29,107,119,146,126,236,250,255,267,379", "estres: {stress}");
    }
}

#[test]
fn new_usa_el_prototype_de_cada_constructor() {
    let src = "function F() {} F.prototype = { k: 'f' };
        function G() {} G.otra = 1; G.prototype = { k: 'g' };
        function H() {} H.prototype = { k: 'h' };
        function D() {} for (let i = 0; i < 50; i++) D['p' + i] = i; for (let i = 0; i < 50; i++) delete D['p' + i];
        D.prototype = { k: 'd1' };
        // Sin `length` ni `name`: su `prototype` va en otra ranura.
        function K() {} delete K.name; delete K.length; K.prototype = { k: 'k' };
        // Diccionario con objetos en otras ranuras ademas de la del `prototype`.
        function Q() {} delete Q.name; delete Q.length; Q.prototype = { k: 'q' }; Q.a = 1; Q.b = { k: 'mal' };
        const B = function () {}.bind(); class C { get k() { return 'c'; } }
        let out = '';
        for (let i = 0; i < 3; i++) {
            out += new F().k + new Q().k + new K().k + new G().k + new H().k + new D().k + new C().k + (new B() instanceof B ? '' : 'x');
            // El diccionario cambia sin cambiar de forma: su `prototype` se mueve de ranura.
            if (i == 1) { delete D.length; delete D.name; }
            D.prototype = { k: 'd' + (i + 2) };
            H.prototype = i == 1 ? 5 : { k: 'h' + i };
            out += Object.getPrototypeOf(new H()) === Object.prototype ? 'O' : '';
            out += '|';
        }
        out";
    for stress in [false, true] {
        let mut rt = common::runtime();
        rt.set_gc_stress(stress);
        assert_eq!(common::ev_in(&mut rt, src), "fqkghd1c|fqkgh0d2cO|fqkgundefinedd3c|", "estres: {stress}");
    }
}

#[test]
fn callbacks_desde_codigo_nativo() {
    let relleno =
        "function relleno_N(a, b) { var t = a + b; for (var i = 0; i < 3; i++) { t += i * 2 } if (t > 100) { return t - 1 } return { t, lista: [a, b, t] } }\n";
    let mut src: String = (0..200).map(|i| relleno.replace("_N", &format!("_{i}"))).collect();
    src.push_str("var out = []; out.push([1, 2, 3].map(x => x * 2).join() + ';' + [5, 1, 4].sort((a, b) => a - b).join() + ';' + [1, 2, 3, 4].filter(x => x & 1).join() + ';' + [1, 2, 3].reduce((p, x) => p + x, 10) + ';' + [1, 2, 3].findLastIndex(x => x < 3)); out.push(['1', '2', '3'].map(Number).join() + ';' + ['10', '10', '10'].map(parseInt).join() + ';' + [1, 2].map(function () { return arguments.length }).join() + ';' + [1, 2].map((...r) => r.length).join()); out.push([1].map(function () { return typeof this }, 5) + ';' + [1].map(function () { 'use strict'; return typeof this }, 5) + ';' + [1].map(Math.max.bind(null, 7))); try { [1, 2, 3].forEach(x => { if (x === 2) throw new Error('corte' + x) }) } catch (e) { out.push(e.message) } try { [1].map(class C {}) } catch (e) { out.push(e.name) } out.push([1, 2, 3].map(x => [x].map(y => [y, y].reduce((a, b) => a + b))).join()); var g = []; [3, 1, 2].sort((a, b) => { g.push(a + b); return a - b }); out.push(g.length > 0); var arr = [1, 2, 3, 4]; out.push(arr.map((x, i, a) => { if (i === 0) a.pop(); return x }).length + ':' + arr.length); out.push(new Int8Array([1, 2, 3]).map(x => x * 3).join() + ';' + new Int8Array([1, 2, 3]).filter(x => x > 1).join() + ';' + Array.from([1, 2], x => x + 1).join()); let k = 0; const objs = []; for (let i = 0; i < 2000; i++) objs.push({ v: i }); out.push(objs.map(o => ({ w: o.v * 2 })).filter(o => o.w % 4 === 0).reduce((s, o) => s + o.w, 0));");
    src.push_str("; [1, 2, 3].map(relleno_5).map(o => o.t).join() + '/' + [1, 2, 3].map(relleno_6).map(o => o.t).join() + '/' + out.join('|')");
    for stress in [false, true] {
        let mut rt = common::runtime();
        rt.set_gc_stress(stress);
        assert_eq!(
            common::ev_in(&mut rt, &src),
            "7,9,11/7,9,11/2,4,6;1,4,5;1,3;16;1|1,2,3;10,NaN,2;3,3;3,3|object;number;7|corte2|TypeError|2,4,6|true|4:3|3,6,9;2,3;2,3|1998000",
            "estres: {stress}"
        );
    }
}

/// Cadena mas numero por el camino rapido (sin ToPrimitive) y metodos de los numeros por el
/// cache de primitivos, que se invalida al cambiar `Number.prototype`.
#[test]
fn cadenas_con_numeros_y_metodos_de_numeros() {
    check(&[
        (
            "[1 + 'a', 'a' + 1.5, 'x' + -0, NaN + 's', 's' + 1e21, 's' + -1e-7, 0 + '' + 0, 'n' + 2 ** 53].join('|')",
            "1a|a1.5|x0|NaNs|s1e+21|s-1e-7|00|n9007199254740992",
        ),
        ("let s = ''; for (let i = 0; i < 2000; i++) s = 'k' + i; s", "k1999"),
        (
            "[true + 1, 1 + false, null + 2, 3 + undefined, true + true, null + null, undefined + null, 1 + { valueOf() { return 5 } }, 's' + true, true + 's'].join()",
            "2,1,2,NaN,2,0,NaN,6,strue,trues",
        ),
        ("let s = 0; for (let i = 0; i < 3000; i++) s += i % 3 > 0; s", "2000"),
        (
            "const P = Number.prototype; let r = new Set(); for (let i = 0; i < 3000; i++) { if (i === 1000) P.toString = function () { return 'P' }; if (i === 2000) delete P.toString; r.add(i % 2 ? (5).toString(2) : i.toString().length) } [...r].join()",
            "1,101,2,3,P,15,[object Number]",
        ),
        (
            "let r = new Set(); for (let i = 0; i < 3000; i++) { if (i === 1000) Number.prototype.toFixed = () => 'F'; if (i === 2000) Object.defineProperty(Number.prototype, 'toFixed', { get() { return () => 'G' } }); r.add((2).toFixed(1) + 'ab'.at(0)) } [...r].join()",
            "2.0a,Fa,Ga",
        ),
        (
            "String.prototype.big = function () { return 'S' }; Number.prototype.big = function () { return 'N' }; const xs = [1, 'a', 2.5, 'b']; let r = new Set(); for (let i = 0; i < 4000; i++) { const x = xs[i & 3]; r.add(x.big() + x.toString() + x.valueOf()) } [...r].join()",
            "N11,Saa,N2.52.5,Sbb",
        ),
    ]);
}

/// Cierres con cero, uno, dos y mas valores capturados (los pocos van dentro de la funcion)
/// que sobreviven a muchas recolecciones con lo capturado como unica referencia.
#[test]
fn cierres_con_pocos_y_muchos_capturados() {
    check(&[(
        "const fs = []; for (let i = 0; i < 3000; i++) { const o = { v: i }, s = 'k' + i, t = [i, i], u = { w: -i }; \
         if (i % 4 === 0) fs.push(() => 1); else if (i % 4 === 1) fs.push(() => o.v); else if (i % 4 === 2) fs.push(() => o.v + s.length); \
         else fs.push(() => o.v + s.length + t[1] + u.w); for (let j = 0; j < 30; j++) ({ a: j, b: [j] }) } \
         let sum = 0; for (const f of fs) sum += f(); let c = 0; const inc = () => ++c, get = () => c; for (let i = 0; i < 1000; i++) inc(); sum + ':' + get()",
        "3382696:1000",
    )]);
}

/// `new` por el marco sencillo y llamadas desde codigo nativo por el suyo: `new.target`, valor
/// devuelto, clases derivadas, y lo que necesita el marco completo (`arguments`, resto, clases
/// llamadas sin `new`).
#[test]
fn marcos_sencillos_de_new_y_de_callbacks() {
    check(&[
        ("function F(a, b) { this.s = a + b; this.t = new.target === F } const f = new F(1, 2); f.s + ':' + f.t", "3:true"),
        ("function G() { this.x = 1; return { y: 2 } } function H() { this.x = 1; return 5 } JSON.stringify([new G(), new H()])", "[{\"y\":2},{\"x\":1}]"),
        (
            "class A { constructor(v) { this.v = v } } class B extends A { constructor() { super(7); this.w = 1 } } const b = new B(); b.v + b.w + (b instanceof A)",
            "9",
        ),
        ("function K() { this.n = arguments.length } function L(...r) { this.n = r.length } new K(1, 2, 3).n + new L(4, 5).n", "5"),
        ("let n = 0; function M() { n++; if (n < 50) new M() } new M(); n", "50"),
        ("[3, 1, 2].sort(function () { return arguments[0] - arguments[1] }).join() + [1, 2].map((...r) => r.length).join()", "1,2,33,3"),
        ("try { [1].map(class C {}) } catch (e) { e instanceof TypeError }", "true"),
        (
            "const o = { k: 2, f(x) { return x * this.k } }; [1, 2, 3].map(o.f, o).join() + [1, 2].map(function (x) { return this === undefined }).join()",
            "2,4,6false,false",
        ),
        ("'use strict'; [1].map(function () { return this === undefined }).join()", "true"),
    ]);
}

#[test]
fn ambitos_y_closures() {
    check(&[
        ("var x = 1; { let x = 2; } x", "1"),
        ("let a = 1; { let a = 2; { let a = 3; } } a", "1"),
        ("function f() { return g(); function g() { return 5 } } f()", "5"),
        ("var fs = []; for (let i = 0; i < 3; i++) fs.push(() => i); fs.map(f => f()).join()", "0,1,2"),
        ("var fs = []; for (var i = 0; i < 3; i++) fs.push(() => i); fs.map(f => f()).join()", "3,3,3"),
        ("function c() { var n = 0; return () => ++n } var k = c(); k(); k(); k()", "3"),
        ("try { x; let x = 1 } catch (e) { e.name }", "ReferenceError"),
        ("try { undefinedVar } catch (e) { e.message }", "undefinedVar is not defined"),
        ("typeof undefinedVar", "undefined"),
        ("const c = 1; try { c = 2 } catch (e) { e.name }", "TypeError"),
        ("var r = (function () { return typeof inner; function inner() {} })(); r", "function"),
        ("var f = function fact(n) { return n < 2 ? 1 : n * fact(n - 1) }; f(5)", "120"),
        ("(function () { 'use strict'; return this })()", "undefined"),
        ("(function () { return this === globalThis })()", "true"),
        ("var o = { m() { return this.v }, v: 3 }; o.m()", "3"),
        ("var o = { v: 4, m() { return (() => this.v)() } }; o.m()", "4"),
        ("function f(a, b = a + 1, ...r) { return a + b + r.length } f(1) + f(1, 1, 1, 1)", "7"),
        ("function f() { return arguments.length + arguments[1] } f(1, 2, 3)", "5"),
        ("function f(a) { arguments[0] = 9; return a } f(1)", "9"),
        ("function f(a) { 'use strict'; arguments[0] = 9; return a } f(1)", "1"),
        ("var [a, , b = 3, ...c] = [1, 2, undefined, 4, 5]; a + b + c.join('')", "445"),
        ("var {p, q: {r = 2} = {}, ...s} = {p: 1, x: 3, y: 4}; p + r + Object.keys(s).join('')", "3xy"),
        ("var a = 1, b = 2; [a, b] = [b, a]; a + '' + b", "21"),
        ("globalThis.zz = 5; zz", "5"),
        ("var v = 1; globalThis.v", "1"),
        ("let l = 1; globalThis.l", "undefined"),
        ("eval('1 + 1')", "2"),
        ("var q = 1; (function () { var q = 2; return eval('q') })()", "2"),
        ("(function () { eval('var w = 3'); return w })()", "3"),
        ("var q = 1; (function () { var q = 2; return (0, eval)('q') })()", "1"),
        ("with ({a: 5}) { a }", "5"),
        ("new Function('a', 'b', 'return a * b')(3, 4)", "12"),
    ]);
}

#[test]
fn control_de_flujo() {
    check(&[
        ("var s = 0; for (var i = 0; i < 10; i++) { if (i % 2) continue; if (i > 6) break; s += i } s", "12"),
        ("var s = ''; for (var k in {a: 1, b: 2}) s += k; s", "ab"),
        ("var s = 0; for (var v of [1, 2, 3]) s += v; s", "6"),
        ("var s = ''; for (var c of 'héllo') s += c + '.'; s", "h.é.l.l.o."),
        ("var i = 0; while (i < 5) i++; do i++; while (i < 3); i", "6"),
        ("a: for (var i = 0; i < 3; i++) for (var j = 0; j < 3; j++) { if (j == 1) continue a; if (i == 2) break a } i + '' + j", "20"),
        ("switch (2) { case 1: 'a'; break; case 2: 'b'; case 3: 'c'; break; default: 'd' }", "c"),
        ("var r = ''; switch (9) { default: r += 'd'; case 1: r += '1' } r", "d1"),
        ("try { throw new Error('x') } catch (e) { e.message } finally { }", "x"),
        ("function f() { try { return 1 } finally { g = 2 } } var g; f() + g", "3"),
        ("function f() { try { throw 1 } catch (e) { return 'c' } finally { return 'f' } } f()", "f"),
        ("function f() { for (var i = 0; i < 3; i++) { try { continue } finally { n++ } } } var n = 0; f(); n", "3"),
        ("var log = ''; try { try { throw 1 } finally { log += 'a' } } catch (e) { log += 'b' + e } log", "ab1"),
        (
            "var it = { [Symbol.iterator]() { return { i: 0, next() { return { done: this.i > 2, value: this.i++ } }, return() { closed = true; return {} } } } }; var closed = false; for (var x of it) { if (x == 1) break } closed",
            "true",
        ),
        ("if (0) 1; else if (1) 2; else 3", "2"),
        ("1; if (false) 2", "undefined"),
        ("label: { break label; }", "undefined"),
        ("throw 5", "Uncaught 5"),
        ("null.x", "TypeError: Cannot read properties of null (reading 'x')"),
        // Como V8: la clave entre comillas simples, tambien un indice.
        ("var n = null; n[0]", "TypeError: Cannot read properties of null (reading '0')"),
        ("var u; u.y = 1", "TypeError: Cannot set properties of undefined (setting 'y')"),
        ("null[Symbol('s')]", "TypeError: Cannot read properties of null (reading 'Symbol(s)')"),
        ("null[Symbol()]", "TypeError: Cannot read properties of null (reading 'Symbol()')"),
        ("null[{}]", "TypeError: Cannot read properties of null (reading '[object Object]')"),
        ("undefined[true]", "TypeError: Cannot read properties of undefined (reading 'true')"),
        ("(void 0)()", "TypeError: (void 0) is not a function"),
        // Lo llamado se nombra con su texto, como en los demas navegadores.
        ("var o = { a: {} }; o.a.metodo(1)", "TypeError: o.a.metodo is not a function"),
        ("var l = [1]; l[0]()", "TypeError: l[0] is not a function"),
        ("var f = 3; f()", "TypeError: f is not a function"),
        ("[1].map(3)", "TypeError: number 3 is not a function"),
    ]);
}

#[test]
fn clases() {
    check(&[
        ("class A { constructor(x) { this.x = x } get d() { return this.x * 2 } static s() { return 's' } } new A(2).d + A.s()", "4s"),
        ("class A { m() { return 'a' } } class B extends A { m() { return super.m() + 'b' } } new B().m()", "ab"),
        ("class A { constructor() { this.v = 1 } } class B extends A { constructor() { super(); this.w = 2 } } var b = new B(); b.v + b.w", "3"),
        (
            "class A { #p = 1; #m() { return this.#p } get v() { return this.#m() + 1 } static has(o) { return #p in o } } new A().v + '' + A.has(new A()) + A.has({})",
            "2truefalse",
        ),
        ("class A { static x = 1; static { A.y = A.x + 1 } y = 5 } A.y + new A().y", "7"),
        ("class A { static #c = 3; static get c() { return A.#c } } A.c", "3"),
        ("class A {} try { A() } catch (e) { e.name }", "TypeError"),
        ("class B extends Object { constructor() { try { this.x } catch (e) { globalThis.err = e.name } super() } } new B(); err", "ReferenceError"),
        ("class A { ['a' + 'b']() { return 1 } } new A().ab()", "1"),
        ("class A extends Array {} var a = new A(); a.push(1, 2); a.length + '' + (a instanceof A) + Array.isArray(a)", "2truetrue"),
        ("var C = class Named { who() { return Named.name } }; new C().who()", "Named"),
        ("class A { static name2 = 'x' } typeof A + A.name", "functionA"),
        ("class A { x = this.constructor.name } new A().x", "A"),
        ("class E extends Error { constructor(m) { super(m); this.name = 'E' } } var e = new E('boom'); e instanceof Error && e.message + e.name", "boomE"),
        ("var o = { __proto__: { hi() { return 'hi' } }, hi() { return super.hi() + '!' } }; o.hi()", "hi!"),
        ("class A { get x() { return 1 } set x(v) { this._x = v } } var a = new A(); a.x = 5; a.x + a._x", "6"),
        ("new.target", "SyntaxError: Unexpected identifier 'target'"),
        ("function F() { return new.target === F } new F() + '' + F()", "[object Object]false"),
        ("function F() { this.a = 1 } F.prototype.b = 2; var f = new F(); '' + f.a + f.b + (f.constructor === F)", "12true"),
    ]);
}

#[test]
fn generadores_y_async() {
    check(&[
        ("function* g() { yield 1; yield 2; return 3 } [...g()].join()", "1,2"),
        ("function* g() { var x = yield 1; yield x * 2 } var i = g(); i.next(); i.next(5).value", "10"),
        ("function* g() { try { yield 1 } finally { yield 9 } } var i = g(); i.next(); i.return(5).value", "9"),
        ("function* a() { yield 1; yield 2 } function* b() { yield 0; yield* a(); yield 3 } [...b()].join('')", "0123"),
        ("function* g() { try { yield 1 } catch (e) { yield 'c' + e } } var i = g(); i.next(); i.throw('x').value", "cx"),
        ("var r = ''; async function f() { r += 'a'; await null; r += 'c' } f(); r += 'b'; r", "ab"),
        ("var o = { *[Symbol.iterator]() { yield* [1, 2, 3] } }; Math.max(...o)", "3"),
        // El `await` o el `yield` del cuerpo de una funcion que esta en los parametros de una
        // flecha no es de esos parametros (Duolingo: `(e, t, r = async e => (await fetch(e)).json()) => ...`).
        ("var f = (a, r = (async e => await e)) => typeof r; f(1)", "function"),
        ("var f = (r = async function () { await 1 }, s = function* () { yield 1 }) => typeof s; f()", "function"),
        ("var f = async (r = async x => await x) => r; typeof f", "function"),
        ("function* g() { var f = (x = yield) => x }", "SyntaxError: Yield or await expression not allowed in formal parameter"),
    ]);
}

/// El texto de lo construido se da entero o no se da: nunca un principio de el.
#[test]
fn new_de_un_nombre_muy_largo() {
    let msg = |path: String| {
        let mut rt = common::runtime();
        common::ev_in(&mut rt, &format!("var o = {{}}; try {{ new o.{path}() }} catch (e) {{ e.message }}"))
    };
    for n in [200, 1022] {
        let name = "a".repeat(n);
        assert_eq!(msg(name.clone()), format!("o.{name} is not a constructor"));
    }
    for n in [1023, 1025, 100_000] {
        assert_eq!(msg("a".repeat(n)), "undefined is not a constructor", "{n}");
    }
}

#[test]
fn eval_entre_parentesis_es_directo() {
    check(&[
        ("(function () { var x = 'l'; return (eval)('x') })()", "l"),
        ("(function () { var x = 'l'; return ((eval))('x') })()", "l"),
        ("(function () { var x = 'l'; return (/* a */ eval /* b */)('x') })()", "l"),
        ("(function () { var x = 'l'; return (eval)(...['x']) })()", "l"),
        ("(function () { (eval)('var w = 3'); return w + ' ' + typeof globalThis.w })()", "3 undefined"),
        ("(function () { 'use strict'; var x = 'l'; return (eval)('x') })()", "l"),
        ("var o = { x: 'w' }; (function () { var x = 'l'; with (o) { return (eval)('x') } })()", "w"),
        ("var o = { eval: function (s) { return this === o && s } }; (function () { with (o) { return (eval)('mio') } })()", "mio"),
        ("(function () { var x = 'l'; return ((a) => (eval)(a))('x') })()", "l"),
        ("(function () { var x = 'l'; return ((a = (eval)('x')) => a)() })()", "l"),
        ("(function () { var x = 'l'; return (function () { return (eval)('x') })() })()", "l"),
        // Con coma, con `?.` o por otro nombre sigue siendo indirecto.
        ("var x = 'g'; (function () { var x = 'l'; return (0, eval)('x') })()", "g"),
        ("var x = 'g'; (function () { var x = 'l'; return eval?.('x') })()", "g"),
        ("var x = 'g'; (function () { var x = 'l'; return (eval)?.('x') })()", "g"),
        ("var x = 'g'; (function () { var x = 'l'; var e = eval; return (e)('x') })()", "g"),
    ]);
}

#[test]
fn caller_de_una_funcion_laxa() {
    check(&[
        ("function f() { return f.caller } function g() { return f() } g() === g", "true"),
        ("function f() { return f.caller } f() + ' ' + f.caller", "null null"),
        ("function f() { return f.caller } (function () { 'use strict'; return f() })()", "null"),
        ("function f() { return f.caller } class A { m() { return f() } } new A().m()", "null"),
        ("function f() { return f.caller } var o = { m() { return f() } }; o.m() === o.m", "true"),
        ("function f() { return f.caller } function g() { return (() => f())() } String(g())", "() => f()"),
        ("function f() { return f.caller } function g() { return f.call(null) } g() === g", "true"),
        ("function f() { return f.caller } function g() { return f.apply(null, []) } g() === g", "true"),
        ("function f() { return f.caller } function g() { return Reflect.apply(f, null, []) } g() === g", "true"),
        ("function f() { return f.caller } var b = f.bind(); function g() { return b() } g() === g", "true"),
        ("function f() { return f.caller } function g() { return eval('f()') } g() === g", "true"),
        ("function f() { return f.caller } function g() { return eval('eval(\"f()\")') } g() === g", "true"),
        ("function f() { return f.caller } globalThis.f = f; function g() { return (0, eval)('f()') } g() === g", "true"),
        ("function f() { return f.caller } function G() { this.r = f() } new G().r === G", "true"),
        ("function f() { return f.caller } function g(n) { return n ? g(n - 1) : f() } g(100) === g", "true"),
        ("function f(n) { return n ? f(n - 1) : f.caller === f } f(2)", "true"),
        ("function f() { return f.caller } function* g() { yield f() } g().next().value === g", "true"),
        ("function f() { return f.caller } var o = { get x() { return f() } }; o.x.name", "get x"),
        ("function f() { return f.caller } var r; function g() { [1].forEach(f); [1].forEach(function h() { r = f() }) } g(); r.name", "h"),
        ("var r = 0; function f() { r = f.caller } function g() { [1].forEach(f) } g(); r", "null"),
        ("function a() { return a.caller.caller.name } function b() { return a() } function c() { return b() } c()", "c"),
        ("function f() { return arguments.callee.caller } function g() { return f() } g() === g", "true"),
        ("function f() { return f.caller } function g() { return Function('h', 'return h()')(f) } g().name", "anonymous"),
        ("function f() {} f.caller = 1; f.arguments = 2; f.caller + ' ' + f.arguments", "null null"),
        (
            "var d = Object.getOwnPropertyDescriptor(Function.prototype, 'caller'); d.get.name + ',' + d.set.name + ',' + (d.get === d.set)",
            "get caller,set caller,false",
        ),
        ("Object.getOwnPropertyDescriptor(Function.prototype, 'arguments').get.call(function () {})", "null"),
        ("try { (function () { 'use strict' }).caller } catch (e) { e.name }", "TypeError"),
        ("try { (() => 1).arguments } catch (e) { e.name }", "TypeError"),
        ("try { Math.max.caller } catch (e) { e.name }", "TypeError"),
        ("try { (function () {}).bind().caller } catch (e) { e.name }", "TypeError"),
        ("try { ({ m() { return this.m.caller } }).m() } catch (e) { e.name }", "TypeError"),
        ("Object.getOwnPropertyNames(Function.prototype).join().includes('arguments,caller')", "true"),
    ]);
}

#[test]
fn arguments_de_una_funcion_activa() {
    check(&[
        ("function f() { return f.arguments } f(1) !== null && f.arguments", "null"),
        ("function f(a) { return [f.arguments.length, f.arguments[0], f.arguments[2], f.arguments === f.arguments] + '' } f(1, 2, 3)", "3,1,3,false"),
        ("function f(a, b, c) { return [f.arguments.length, 1 in f.arguments] + '' } f(1)", "1,false"),
        ("function f(a) { a = 5; var x = f.arguments; x[0] = 9; return a + ',' + x[0] } f(1)", "5,9"),
        ("function f(a) { return f.arguments[0] + a() } f(function () { return '!' }).slice(-1)", "!"),
        ("function f(a) { var k = function () { return a }; return f.arguments[0] + k() } f(1)", "2"),
        ("function f(x) { return g() } function g() { return f.arguments[0] } f('z')", "z"),
        // Desde fuera de `f` se sabe cuantos eran, no los que sobraban (`docs/estado/js.md`).
        ("function g() { return f.arguments.length + f.arguments[0] } function f(a) { return g() } f('a', 'b')", "2a"),
        ("function f(n) { return n ? f(n - 1) : f.arguments[0] } f(3)", "0"),
        ("function f() { return arguments.length + ',' + f.arguments[1] } f(1, 2)", "2,2"),
        ("function f(a, ...r) { return f.arguments[2] } f(1, 2, 3)", "3"),
        ("function f(a) { return f.arguments[2].join() } [0].map(f)[0]", "0"),
        ("function f() { return f.arguments.callee === f } f()", "true"),
        ("function f() { return Object.prototype.toString.call(f.arguments) } f()", "[object Arguments]"),
        ("function f() { return f.arguments.length + f.arguments[1] } f.apply(null, ['a', 'b'])", "2b"),
        ("var o = new Function('return function f() { return f.arguments[0] }')(); o(7)", "7"),
    ]);
}

/// El codigo de `eval` y `new Function` sale en las pilas como en Chrome: `eval` si no tiene
/// nombre, y quien lo pidio.
#[test]
fn pilas_de_codigo_dinamico() {
    let pila = |cuerpo: &str| {
        common::ev(&format!(
            "function fuera(s) {{ return eval(s) }}\nfunction S() {{ return new Error('x').stack }}\nvar r;\ntry {{ r = {cuerpo} }} catch (e) {{ r = e.stack }}\nr.split('\\n    at ').slice(1, 3).join('|')"
        ))
    };
    let casos = [
        ("fuera('null.x')", "eval (eval at fuera (test.js:1:28), <anonymous>:1:6)|fuera (test.js:1:28)"),
        (
            "fuera('(function dentro() { return undefined.y })()')",
            "dentro (eval at fuera (test.js:1:28), <anonymous>:1:39)|eval (eval at fuera (test.js:1:28), <anonymous>:1:43)",
        ),
        (
            "fuera('eval(\"null.z\")')",
            "eval (eval at <anonymous> (eval at fuera (test.js:1:28)), <anonymous>:1:6)|eval (eval at fuera (test.js:1:28), <anonymous>:1:1)",
        ),
        ("fuera('(function () { return S() })()')", "S (test.js:2:23)|eval (eval at fuera (test.js:1:28), <anonymous>:1:23)"),
        ("fuera('S()\\n//# sourceURL=mio.js')", "S (test.js:2:23)|eval (mio.js:1:1)"),
        ("new Function('return new Error(1).stack')()", "eval (eval at <anonymous> (test.js:4:11), <anonymous>:3:8)|test.js:4:52"),
        // Un error de sintaxis: solo los marcos de quien pidio compilar.
        ("fuera('var 1x')", "fuera (test.js:1:28)|test.js:4:11"),
        ("new Function('}')", "new Function (<anonymous>)|test.js:4:11"),
    ];
    let mal: Vec<_> = casos.iter().map(|(c, e)| (c, pila(c), e)).filter(|(_, r, e)| r != *e).collect();
    assert!(mal.is_empty(), "{mal:#?}");
}

/// El sitio que se da al anfitrion para un error de `eval`: dentro del texto, con el fichero del
/// script que lo pidio.
#[test]
fn sitio_de_un_error_de_codigo_dinamico() {
    for (src, linea, columna) in [
        ("JSON.parse('{')", 1, 6),
        ("\n  new Function('}')", 2, 3),
        ("eval('null.x')", 1, 6),
        ("eval('\\n var 1x')", 2, 7),
        ("eval(\"eval('\\\\n null.x')\")", 2, 7),
    ] {
        let mut rt = sillar_js::Runtime::new(sillar_js::Limits::default());
        let e = rt.eval(src, "http://a/b.js").unwrap_err();
        assert_eq!((e.source.as_str(), e.line), ("http://a/b.js", linea), "{src}: {e:?}");
        assert!(e.column.abs_diff(columna) <= 1, "{src}: {e:?}");
    }
}

/// Los marcos se nombran como en Chrome: la propiedad `name`, el nombre inferido de donde se
/// guardo la funcion y el tipo del receptor solo delante de un identificador.
#[test]
fn nombres_de_marco_como_v8() {
    let casos = [
        ("var w = {}; w.x = function () { return new Error().stack }; return w.x()", "w.x"),
        ("var w = {}; w.x = function () { return new Error().stack }; var g = w.x; return g()", "w.x"),
        ("function P() {} P.prototype.bar = function () { return new Error().stack }; return new P().bar()", "P.bar"),
        ("function Q() { this.zz = function () { return new Error().stack } } return new Q().zz()", "Q.zz"),
        ("function Up() { var i = () => { this.in2 = () => new Error().stack }; i() } return new Up().in2()", "Up.in2"),
        ("var arr = [function () { return new Error().stack }]; var g = arr[0]; return g()", "arr"),
        ("var arr = [function () { return new Error().stack }]; return arr[0]()", "Array.arr"),
        ("return [function () { return new Error().stack }][0]()", "Array.<anonymous>"),
        ("var o = {}; o[0] = function () { return new Error().stack }; return o[0]()", "o.<computed>"),
        ("var k = 'dyn', o = {}; o[k] = function () { return new Error().stack }; return o[k]()", "o.<computed> [as dyn]"),
        ("var p = {}; p.q = p.r = function () { return new Error().stack }; return p.q()", "p.q.p.r"),
        ("var z = { list: [function () { return new Error().stack }] }; var g = z.list[0]; return g()", "z.list"),
        ("var ns = { a: {} }; ns.a.fn = function () { return new Error().stack }; return ns.a.fn()", "ns.a.fn"),
        ("var w = {}; w.x = true ? function () { return new Error().stack } : 0; return w.x()", "w.x"),
        ("var w = {}; w['e f'] = function () { return new Error().stack }; return w['e f']()", "w.e f"),
        ("var o = { 'a b': function () { return new Error().stack } }; return o['a b']()", "a b"),
        ("var o = { 5() { return new Error().stack } }; return o[5]()", "5"),
        ("var o = { ['a' + 'b']() { return new Error().stack } }; return o.ab()", "Object.ab"),
        ("function fn() { return new Error().stack } Object.defineProperty(fn, 'name', { value: 'zzz' }); return fn()", "zzz"),
        ("class K { static name() {} m() { return new Error().stack } } return new K().m()", "K.m"),
        ("class C { #h() { return new Error().stack } h() { return this.#h() } } return new C().h()", "#h"),
        // Argumento de una llamada: no se guarda en ningun sitio.
        ("var v = [1].map(function () { return new Error().stack }); return v[0]", "<anonymous>"),
        ("return (function () { return new Error().stack })()", "<anonymous>"),
    ];
    let mal: Vec<_> = casos
        .iter()
        .map(|(c, e)| {
            let marco = common::ev(&format!(
                "var s = (function () {{ {c} }})(); var l = s.split('\\n')[1].trim().slice(3); var i = l.lastIndexOf(' (test.js'); i < 0 ? '<anonymous>' : l.slice(0, i)"
            ));
            (c, marco, e)
        })
        .filter(|(_, r, e)| r != *e)
        .collect();
    assert!(mal.is_empty(), "{mal:#?}");
}

/// La pila de un error lanzado tras un `await` lleva a quienes esperan, como en V8.
#[test]
fn pilas_asincronas() {
    let mut rt = sillar_js::Runtime::new(sillar_js::Limits::default());
    let src = "var r = [];
var marcos = e => r.push(e.stack.split('\\n').slice(1).map(l => l.trim().slice(3).replace(/test\\.js:/g, '')).join('|'));
async function A() { await B() }
async function B() { await C() }
async function C() { await 0; throw new Error('x') }
A().catch(marcos);
class P { static async todo() { await Promise.all([1, 2].map(async v => { await null; if (v === 2) throw new Error('y') })) } }
P.todo().catch(marcos);
async function D() { await Promise.resolve().then(function h() { throw new Error('z') }) }
D().catch(marcos);
(async function F() { await Promise.race([(async function G() { await 0; throw new Error('r') })()]) })().catch(marcos);
var o = { async *g() { await 0; yield 1; throw new Error('g') } };
(async function E() { for await (const x of o.g()) {} })().catch(marcos);";
    rt.eval(src, "test.js").unwrap();
    rt.run_microtasks().unwrap();
    let v = rt.eval("r.sort().join('\\n')", "r.js").unwrap();
    let got = rt.value_to_string(v).unwrap();
    let want = ["C (5:37)|async B (4:22)|async A (3:22)", "h (9:72)|async D (9:22)", "7:106|async Promise.all (index 1)|async P.todo (7:33)"];
    for w in want {
        assert!(got.lines().any(|l| l.replace("test.js:", "") == w.replace("test.js:", "")), "falta {w} en:\n{got}");
    }
    // El generador asincrono esperado sale tras el; `race` y `then(resolve)` no dejan marco.
    assert!(got.lines().any(|l| l.starts_with("G (") && l.contains("|async F (")), "{got}");
    assert!(got.lines().any(|l| l.starts_with("Object.g (") && l.contains("|E (")), "{got}");
}

/// El nombre inferido de una funcion compilada tarde sigue vivo cuando ya no queda nada de la
/// unidad en que se escribio.
#[test]
fn nombre_inferido_de_una_funcion_aplazada_tras_recoger() {
    for estres in [false, true] {
        let mut rt = common::runtime();
        rt.set_gc_stress(estres);
        // Mas de 4 KiB de fuente y la funcion de mas de 64 unidades: se aplaza. `contenedor` es una
        // variable local: su nombre solo esta en las constantes de la unidad de fuera.
        let src = format!(
            "var w = (function () {{ var contenedor = {{}}; contenedor.metodo_aplazado = function () {{ var relleno = 'de sobra para pasar del minimo'; return new Error().stack }}; return contenedor }})(); //{}",
            "-".repeat(5000)
        );
        rt.eval(&src, "test.js").unwrap();
        common::ev_in(&mut rt, "w.metodo_aplazado(); 0");
        rt.collect_garbage();
        common::ev_in(&mut rt, "var basura = []; for (var i = 0; i < 200; i++) basura.push('cadena nueva ' + i); basura = null");
        rt.collect_garbage();
        let pila = common::ev_in(&mut rt, "w.metodo_aplazado()");
        assert!(pila.contains("at contenedor.metodo_aplazado (test.js"), "estres {estres}: {pila}");
    }
}

/// Cada forma de volver a entrar en el script desde codigo nativo, llamando a `g` otra vez.
const REENTRADAS: &[&str] = &[
    "g.apply(null, [])",
    "g.call(null)",
    "Reflect.apply(g, null, [])",
    "g.bind()()",
    "g(...[])",
    "[1].forEach(g)",
    "[1].map(g)",
    "[2, 1].sort(g)",
    "'a'.replace('a', g)",
    "({ set a(v) { g() } }).a = 1",
    "+{ valueOf: g }",
    "String({ toString: g })",
    "new Proxy({}, { get: g }).x",
    "new Proxy(g, {})()",
    "Reflect.construct(function () { g() }, [])",
    "for (const x of (function* () { yield g() })()) {}",
    "[...(function* () { yield* (function* () { yield g() })() })()]",
    "JSON.stringify({ toJSON: g })",
    "JSON.parse('1', g)",
    "Array.from([1], g)",
];

/// Recursion sin fin (`0`) o hasta `hasta` niveles por cada forma, en un hilo de `pila` bytes que
/// declara `gasto` para los scripts: el nombre del error (o nada) y el nivel alcanzado.
fn hondo(pila: usize, gasto: Option<usize>, hasta: u32) -> Vec<(&'static str, String)> {
    std::thread::Builder::new()
        .stack_size(pila)
        .spawn(move || {
            if let Some(g) = gasto {
                sillar_js::set_thread_stack_budget(g);
            }
            REENTRADAS
                .iter()
                .map(|&body| {
                    let src = format!(
                        "var n = 0, e = ''; function g() {{ n++; if (n !== {hasta}) {{ {body} }} return 1 }} try {{ g() }} catch (x) {{ e = x.name }} e + ' ' + n"
                    );
                    (body, common::ev(&src))
                })
                .collect()
        })
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn recursion_por_reentradas_nativas_hasta_donde_da_la_pila() {
    let cortas: Vec<_> = hondo(PAGINA.0, Some(PAGINA.1), 3000).into_iter().filter(|(_, r)| r != " 3000").collect();
    assert!(cortas.is_empty(), "no llegan a 3000 niveles: {cortas:?}");
}

/// La pila de los hilos de verdad (lo que reserva el hilo y lo que pueden gastar los scripts):
/// el de la pagina (`sillar-renderer`) y el de un worker (`WORKER_STACK_BYTES`).
const PAGINA: (usize, usize) = (64 << 20, 24 << 20);
const WORKER: (usize, usize) = (32 << 20, 16 << 20);

/// Sin fin, en hilos sin declarar nada (los de prueba, y uno como el principal) y en los que declaran: un
/// `RangeError` en todas, sin desbordar la pila de verdad.
#[test]
fn recursion_sin_fin_por_reentradas_nativas() {
    for (pila, gasto) in
        [(2 << 20, None), (1 << 20, None), (1 << 20, Some(256 << 10)), (32 << 20, Some(24 << 20)), (PAGINA.0, Some(PAGINA.1)), (WORKER.0, Some(WORKER.1))]
    {
        for (body, r) in hondo(pila, gasto, 0) {
            assert!(r.starts_with("RangeError "), "{body} con {pila} y {gasto:?}: {r}");
        }
    }
}

/// Las recursiones que no pasan por el script tambien se cortan por la pila: cadenas de proxies y de
/// funciones ligadas, y estructuras anidadas en `JSON` y `flat`.
#[test]
fn recursion_nativa_sin_script() {
    check(&[
        ("var f = function () { return 1 }; for (var i = 0; i < 100000; i++) f = new Proxy(f, {}); try { f() } catch (e) { e.name }", "RangeError"),
        ("var b = function () {}; for (var i = 0; i < 100000; i++) b = b.bind(); try { ({}) instanceof b } catch (e) { e.name }", "RangeError"),
        ("var a = []; for (var i = 0; i < 100000; i++) a = [a]; try { JSON.stringify(a); 'ok' } catch (e) { e.name }", "RangeError"),
        ("var a = []; for (var i = 0; i < 100000; i++) a = [a]; try { a.flat(Infinity); 'ok' } catch (e) { e.name }", "RangeError"),
    ]);
}

/// Los errores al guardar, actualizar y desestructurar caen en la columna de V8.
#[test]
fn columnas_de_error_como_v8() {
    let casos: &[(&str, u32)] = &[
        (r#"var a=null; a.zz=1"#, 17),
        (r#"var a=null; a  .  zz   =  1"#, 24),
        (r#"var a=null; a["zz"]   =  1"#, 23),
        (r#"var a=null; a.zz   +=  1"#, 13),
        (r#"var a=null; a.zz  ++"#, 13),
        (r#"var a=null; a[0]   =  1"#, 20),
        (r#"var i=0,a=null; a[i]   =  1"#, 24),
        (r#""use strict"; var a=Object.freeze({zz:1}); a.zz   =  1"#, 51),
        (r#""use strict"; var a=Object.freeze({zz:1}); a.zz   +=  1"#, 51),
        (r#""use strict"; var a=Object.freeze([1]); a[0]   =  2"#, 48),
        (r#""use strict"; var a=Object.freeze({zz:1}); a.zz   ++"#, 51),
        (r#""use strict"; var i="zz",a=Object.freeze({zz:1}); a[i]   =  2"#, 58),
        (r#"var a=null; a.b.c.d = 1"#, 15),
        (r#"var a={}; a.b.c   =   1"#, 19),
        (r#"var a=null; ++a.zz"#, 13),
        (r#"var a=null; a.zz ||= 1"#, 13),
        (r#"var a=null; ++  a[0]"#, 13),
        (r#"var a=null,x=5; a.zz = x"#, 22),
        (r#"var a=null; a.zz = a"#, 18),
        (r#"var a=null,x={}; a.zz = x.y"#, 23),
        (r#"var a=null; a[ 1+2 ] = 3"#, 22),
        (r#"const [x] = 5"#, 13),
        (r#"const [  x  ] = 5"#, 17),
        (r#"const {b} = null"#, 8),
        (r#"const {   b   } = null"#, 11),
        (r#"let x; ({ x } = null)"#, 11),
        (r#"let x; [x] = {}"#, 12),
        (r#"var {a, b} = undefined"#, 6),
        (r#"const {a: {c}} = {}"#, 12),
        (r#"var n=null; const {b} = n"#, 20),
        (r#"var n=1; const [q] = n"#, 22),
        (r#"(function({p}){})()"#, 12),
        (r#"var f=()=>null; const {w} = f()"#, 24),
        (r#"var a=null; a.b"#, 15),
        (r#"var a=null; a  .  b"#, 19),
        (r#"var a=null; a["b"]"#, 14),
        (r#"var a={}; a.b.c.d"#, 15),
        (r#"var a=null; a [ 0 ]"#, 15),
        (r#"var a=null; a.b()"#, 15),
        (r#"var a={}; a.b()"#, 13),
        (r#"var a={b:{}}; a.b.c()"#, 19),
        (r#"var a={}; a["b"]()"#, 17),
        (r#"var f; f ()"#, 8),
        (r#"var a; new a()"#, 8),
        (r#"var a={}; new a.b.c()"#, 19),
        (r#"var a={}; a.b`x`"#, 14),
        (r#"var x=1; x instanceof x"#, 12),
        (r#""a" in 1"#, 5),
        (r#"for (const q of 1) {}"#, 17),
        (r#"[...1]"#, 5),
        (r#"var a=null; ({...a, b: a.c})"#, 26),
        (r#"var a; `${a.b}`"#, 13),
        (r#"var o={}; o.p.q.r = 1"#, 15),
        (r#"var a; a?.b; a.b"#, 16),
        (r#"var a={}; a.b.c ?? 1"#, 15),
        (r#"var a=null; delete a.b"#, 13),
        (r#"const c=1; c = 2"#, 14),
        (r#"const c=1; c++"#, 13),
        (r#"const c=1; c += 1"#, 14),
        (r#""use strict"; zz = 1"#, 18),
    ];
    let mal: Vec<_> = casos
        .iter()
        .map(|&(src, col)| {
            let src = src.replace('\\', "\\\\").replace('\'', "\\'");
            let got = common::ev(&format!("try {{ new Function('{src}')() }} catch (e) {{ /<anonymous>:\\d+:(\\d+)/.exec(e.stack)[1] }}"));
            (src, got, col)
        })
        .filter(|(_, got, col)| *got != col.to_string())
        .collect();
    assert!(mal.is_empty(), "{mal:#?}");
}

/// `stack` es un accesor propio, como en V8: antes que `message`, sin heredarse y escribible.
#[test]
fn propiedad_stack_como_v8() {
    let casos: &[(&str, &str)] = &[
        ("Object.getOwnPropertyNames(new Error('x', { cause: 1 })).join()", "stack,message,cause"),
        ("try { null.x } catch (e) { Object.getOwnPropertyNames(e).join() }", "stack,message"),
        ("Object.getOwnPropertyNames(new AggregateError([], 'x')).join()", "stack,message,errors"),
        (
            "const a = Object.getOwnPropertyDescriptor(new Error(), 'stack'), b = Object.getOwnPropertyDescriptor(new TypeError(), 'stack'); [a.get === b.get, a.set === b.set, a.enumerable, a.configurable, a.get.name, a.set.length].join()",
            "true,true,false,true,,1",
        ),
        ("const e = new Error('p'); [Object.create(e).stack, typeof e.stack].join()", ",string"),
        ("const e = Object.freeze(new Error('f')); e.stack = 'n'; e.stack", "n"),
        (
            "const d = Object.getOwnPropertyDescriptor(new Error(), 'stack'); const o = {}; d.set.call(o, 1); [d.get.call(o), d.get.call(1), Object.keys(o).length].join()",
            ",,0",
        ),
        (
            "const o = { name: 'N', message: 'M' }; Error.captureStackTrace(o); [o.stack.split('\\n')[0], typeof Object.getOwnPropertyDescriptor(o, 'stack').get].join()",
            "N: M,function",
        ),
        (
            "const l = Error.stackTraceLimit; Error.stackTraceLimit = undefined; const e = new Error('z'); Error.stackTraceLimit = l; [e.stack, Object.getOwnPropertyNames(e)].join()",
            ",stack,message",
        ),
    ];
    for (src, want) in casos {
        assert_eq!(common::ev(src), *want, "{src}");
    }
    // El par de accesores es comun: sigue valiendo tras recoger, y redefinirlo en un error (al
    // congelarlo) no cambia el de los demas.
    let mut rt = sillar_js::Runtime::new(sillar_js::Limits::default());
    rt.set_gc_stress(true);
    let src = "const l = []; for (let i = 0; i < 50; i++) { const e = new Error('x' + i); if (i % 2) Object.freeze(e); l.push(e) } \
        l.every((e, i) => e.stack.startsWith('Error: x' + i) && Object.getOwnPropertyDescriptor(e, 'stack').configurable === !(i % 2))";
    assert_eq!(common::ev_in(&mut rt, src), "true");
}

/// `Error.prepareStackTrace` recibe los `CallSite` de V8 la primera vez que se lee `stack`.
#[test]
fn prepare_stack_trace_como_v8() {
    let puesto = "Error.prepareStackTrace = (e, s) => s; ";
    let casos: &[(&str, &str)] = &[
        (
            "let n = 0; let visto; Error.prepareStackTrace = function (e, s) { n++; visto = [this === Error, e.message, Array.isArray(s)]; return { n } }; const e = new Error('m'); const antes = n; const r = [antes, e.stack.n, e.stack === e.stack, n]; r.concat(visto).join()",
            "0,1,true,1,true,m,true",
        ),
        // Puesto despues de capturar tambien vale, hasta la primera lectura.
        ("const e = new Error('tarde'); Error.prepareStackTrace = () => 'L'; e.stack", "L"),
        ("const o = {}; Error.captureStackTrace(o); Error.prepareStackTrace = () => 'C'; o.stack", "C"),
        ("const e = new Error('leido'); e.stack; Error.prepareStackTrace = () => 'X'; e.stack.split('\\n')[0]", "Error: leido"),
        ("const e = new Error(); e.stack = 'mio'; Error.prepareStackTrace = () => 'X'; e.stack", "mio"),
        (
            "function f() { return new Error() } class K { m() { return f() } } function C() { this.e = f() } \
             const dar = () => [f(), new K().m(), eval('f()'), [0].map(() => f())[0], new C().e]; const see = e => e.stack.map(c => [String(c), c.getLineNumber(), \
             c.getColumnNumber(), c.getFileName(), c.getFunctionName(), c.getTypeName(), c.getMethodName(), c.isEval(), c.isConstructor(), c.isToplevel()].join()).join(';'); \
             const hook = (e, s) => s; const [antes, tarde] = [true, false].map(pronto => { if (pronto) Error.prepareStackTrace = hook; else delete Error.prepareStackTrace; \
             const errores = dar(); Error.prepareStackTrace = hook; return errores.map(see); }); tarde.map((s, i) => s === antes[i] || s + ' != ' + antes[i]).join()",
            "true,true,true,true,true",
        ),
        ("Error.prepareStackTrace = () => 'A'; const e = new Error('q'); delete Error.prepareStackTrace; e.stack.split('\\n')[0]", "Error: q"),
        ("Error.prepareStackTrace = () => 'P'; const o = {}; Error.captureStackTrace(o); try { null.x } catch (e) { o.stack + e.stack }", "PP"),
        ("Error.prepareStackTrace = () => new Error('dentro').stack.split('\\n')[0]; new Error('m').stack", "Error: dentro"),
        ("Error.prepareStackTrace = () => { throw new TypeError('no') }; const e = new Error(); try { e.stack } catch (x) { x.message }", "no"),
        ("Error.prepareStackTrace = 5; typeof new Error().stack", "string"),
    ];
    for (src, want) in casos {
        assert_eq!(common::ev(src), *want, "{src}");
    }
    let sitios: &[(&str, &str)] = &[
        (
            "function f() { return new Error().stack } const c = f()[0]; [c.getFunctionName(), c.getMethodName(), c.getTypeName(), c.isToplevel(), c.getLineNumber(), c.getColumnNumber(), typeof c.getThis(), c.getFunction() === f, c.isEval(), c.isNative()].join()",
            "f,,,true,1,62,object,true,false,false",
        ),
        (
            "class K { m() { return new Error().stack } } const o = { a: function () { return new Error().stack } }; const c = new K().m()[0], d = o.a()[0]; [c.getTypeName(), c.getMethodName(), d.getTypeName(), d.getMethodName(), d.getFunctionName(), String(d).startsWith('Object.a (')].join()",
            "K,m,Object,a,a,true",
        ),
        (
            "const s = [1].map(function cb() { return new Error().stack })[0]; s.map(c => [c.getFunctionName(), typeof c.getThis(), typeof c.getFunction()].join(':')).join()",
            "cb:object:function,map:undefined:undefined,:undefined:undefined",
        ),
        (
            "function laxa() { return new Error().stack } function estricta() { 'use strict'; return laxa() } estricta().map(c => [c.getFunctionName(), typeof c.getFunction()].join(':')).join()",
            "laxa:function,estricta:undefined,:undefined",
        ),
        (
            "const c = eval('new Error().stack')[0]; [c.isEval(), c.getFunctionName(), c.getFileName(), c.getEvalOrigin().startsWith('eval at ')].join()",
            "true,eval,,true",
        ),
        (
            "const c = new Error().stack[0], P = Object.getPrototypeOf(c); const r = [P.constructor.name, Object.getOwnPropertyNames(P).length, Object.getOwnPropertyNames(c).length]; try { P.getLineNumber.call({}) } catch (e) { r.push(e.message) } try { new P.constructor() } catch (e) { r.push(e.name) } r.join()",
            "CallSite,23,0,CallSite method getLineNumber expects CallSite as receiver,TypeError",
        ),
    ];
    for (src, want) in sitios {
        let src = format!("{puesto}{src}");
        assert_eq!(common::ev(&src), *want, "{src}");
    }
}

/// Lo que dice Chrome 159 de cada fallo: las webs comparan y registran estos textos.
#[test]
fn textos_de_los_errores_como_v8() {
    for (src, want) in [
        // Escribir, borrar y definir.
        ("'use strict'; Object.freeze({a: 1}).a = 2", "Cannot assign to read only property 'a' of object '#<Object>'"),
        ("'use strict'; Object.freeze([1])[0] = 2", "Cannot assign to read only property '0' of object '[object Array]'"),
        ("'use strict'; 'abc'.length = 2", "Cannot assign to read only property 'length' of string 'abc'"),
        ("'use strict'; var o = { get a() { return 1 } }; o.a = 2", "Cannot set property a of #<Object> which has only a getter"),
        ("'use strict'; var s = 'abc'; s.foo = 1", "Cannot create property 'foo' on string 'abc'"),
        ("'use strict'; Object.preventExtensions({}).z = 1", "Cannot add property z, object is not extensible"),
        ("'use strict'; delete Object.prototype", "Cannot delete property 'prototype' of function Object() { [native code] }"),
        ("Object.defineProperty(Object.freeze({}), 'a', {value: 1})", "Cannot define property a, object is not extensible"),
        ("Object.defineProperty(Object.freeze({a: 1}), 'a', {value: 2})", "Cannot redefine property: a"),
        // Operadores.
        ("'a' in 1", "Cannot use 'in' operator to search for 'a' in 1"),
        ("var o = null; 'a' in o", "Cannot use 'in' operator to search for 'a' in null"),
        ("1 instanceof 2", "Right-hand side of 'instanceof' is not an object"),
        ("({}) instanceof (() => 1)", "Function has non-object prototype 'undefined' in instanceof check"),
        // Iteracion y desestructuracion.
        ("var o = {}; for (const x of o.p) {}", "o.p is not iterable"),
        ("for (const x of 1) {}", "1 is not iterable"),
        ("var [a] = {}", "{} is not iterable"),
        ("[...undefined]", "undefined is not iterable"),
        ("var [a] = 5", "5 is not iterable"),
        ("(function*() { yield* 1 })().next()", "number 1 is not iterable (cannot read property Symbol(Symbol.iterator))"),
        ("var {a: {b}} = {}", "Cannot read properties of undefined (reading 'b')"),
        ("var x; ({a: x} = null)", "Cannot destructure property 'a' of 'null' as it is null."),
        ("var o = {}; o[\"b c\"]()", "o.b c is not a function"),
        ("new WeakSet([1])", "Invalid value used in weak set"),
        ("new Set(1)", "number 1 is not iterable (cannot read property Symbol(Symbol.iterator))"),
        ("const {a} = null", "Cannot destructure property 'a' of 'null' as it is null."),
        ("var o = {}; var {a, b} = o.z", "Cannot destructure property 'a' of 'o.z' as it is undefined."),
        ("var {} = null", "Cannot destructure 'null' as it is null."),
        // JSON.
        ("JSON.parse('{a:1}')", "Expected property name or '}' in JSON at position 1 (line 1 column 2)"),
        ("JSON.parse('[1,]')", "Unexpected token ']', \"[1,]\" is not valid JSON"),
        ("JSON.parse('')", "Unexpected end of JSON input"),
        ("JSON.parse(undefined)", "\"undefined\" is not valid JSON"),
        ("JSON.parse('<html>')", "Unexpected token '<', \"<html>\" is not valid JSON"),
        ("JSON.parse('[\\n1,\\n2,\\n}')", "Unexpected token '}', \"[\n1,\n2,\n}\" is not valid JSON"),
        ("JSON.parse('abcdefghijklmnopqrstuvwxyz')", "Unexpected token 'a', \"abcdefghij\"... is not valid JSON"),
        ("JSON.parse('{\"a\":1}x')", "Unexpected non-whitespace character after JSON at position 7 (line 1 column 8)"),
        ("JSON.parse('\"abc')", "Unterminated string in JSON at position 4 (line 1 column 5)"),
        (
            "var o = {a: {b: []}}; o.a.b.push(o); JSON.stringify(o)",
            "Converting circular structure to JSON\n    --> starting at object with constructor 'Object'\n    |     property 'a' -> object with constructor 'Object'\n    |     property 'b' -> object with constructor 'Array'\n    --- index 0 closes the circle",
        ),
        // Biblioteca.
        ("Array.prototype.forEach.call(null)", "Array.prototype.forEach called on null or undefined"),
        ("[1].map(2)", "number 2 is not a function"),
        ("Map.prototype.get.call({})", "Method Map.prototype.get called on incompatible receiver #<Object>"),
        // El receptor, como `Object::NoSideEffectsToString` de V8.
        ("Map.prototype.get.call(Map.prototype)", "Method Map.prototype.get called on incompatible receiver #<Map>"),
        ("Promise.prototype.then.call(Promise.prototype)", "Method Promise.prototype.then called on incompatible receiver #<Promise>"),
        ("Promise.prototype.then.call([])", "Method Promise.prototype.then called on incompatible receiver [object Array]"),
        (
            "const P = Object.getPrototypeOf(Uint8Array.prototype); Object.getOwnPropertyDescriptor(P, 'length').get.call(Uint8Array.prototype)",
            "Method get TypedArray.prototype.length called on incompatible receiver [object Object]",
        ),
        (
            "const P = Object.getPrototypeOf(Uint8Array.prototype); Object.getOwnPropertyDescriptor(P, 'byteLength').get.call({})",
            "Method get TypedArray.prototype.byteLength called on incompatible receiver #<Object>",
        ),
        (
            "const P = Object.getPrototypeOf(Uint8Array.prototype); Object.getOwnPropertyDescriptor(P, 'byteOffset').get.call(1n)",
            "Method get TypedArray.prototype.byteOffset called on incompatible receiver 1",
        ),
        (
            "const P = Object.getPrototypeOf(Uint8Array.prototype); Object.getOwnPropertyDescriptor(P, 'buffer').get.call(Symbol('q'))",
            "Method get %TypedArray%.prototype.buffer called on incompatible receiver Symbol(q)",
        ),
        ("Uint8Array.prototype.subarray.call(new RangeError('x'))", "Method %TypedArray%.prototype.subarray called on incompatible receiver RangeError: x"),
        ("Uint8Array.prototype.at.call(new Number(1), 0)", "Method %TypedArray%.prototype.at called on incompatible receiver [object Number]"),
        ("Uint8Array.prototype.join.call(null)", "Method %TypedArray%.prototype.join called on incompatible receiver null"),
        ("Uint8Array.prototype.toLocaleString.call('s')", "Method %TypedArray%.prototype.toLocaleString called on incompatible receiver s"),
        ("Uint8Array.prototype.sort.call(new Proxy([], {}))", "Method %TypedArray%.prototype.sort called on incompatible receiver [object Object]"),
        ("Uint8Array.prototype.toSorted.call(Object.create(null))", "Method %TypedArray%.prototype.toSorted called on incompatible receiver [object Object]"),
        ("Uint8Array.prototype.toReversed.call(function f() {})", "Method %TypedArray%.prototype.toReversed called on incompatible receiver function f() {}"),
        ("Uint8Array.prototype.slice.call(new class Foo {})", "Method %TypedArray%.prototype.slice called on incompatible receiver #<Foo>"),
        ("Uint8Array.prototype.set.call({}, [])", "this is not a typed array."),
        ("Uint8Array.prototype.map.call([], x => x)", "this is not a typed array."),
        (
            "Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'byteLength').get.call(new Int8Array(1))",
            "Method get ArrayBuffer.prototype.byteLength called on incompatible receiver [object Int8Array]",
        ),
        ("ArrayBuffer.prototype.byteLength", "Method get ArrayBuffer.prototype.byteLength called on incompatible receiver #<ArrayBuffer>"),
        ("ArrayBuffer.prototype.slice.call({})", "Method ArrayBuffer.prototype.slice called on incompatible receiver #<Object>"),
        (
            "ArrayBuffer.prototype.transferToFixedLength.call({})",
            "Method ArrayBuffer.prototype.transferToFixedLength called on incompatible receiver #<Object>",
        ),
        ("DataView.prototype.byteLength", "Method get DataView.prototype.byteLength called on incompatible receiver #<DataView>"),
        ("DataView.prototype.getInt8.call({}, 0)", "Method DataView.prototype.getInt8 called on incompatible receiver #<Object>"),
        ("DataView.prototype.setBigUint64.call([], 0)", "Method DataView.prototype.setBigUint64 called on incompatible receiver [object Array]"),
        ("new Intl.NumberFormat('??')", "Invalid language tag: ??"),
        ("Intl.getCanonicalLocales('en_US')", "Invalid language tag: en_US"),
        ("new Intl.Locale('??')", "Incorrect locale information provided"),
        ("Symbol.prototype.toString.call(1)", "Symbol.prototype.toString requires that 'this' be a Symbol"),
        ("Reflect.get(1)", "Reflect.get called on non-object"),
        ("Object.setPrototypeOf({}, 5)", "Object prototype may only be an Object or null: 5"),
        ("'a'.repeat(-1)", "Invalid count value: -1"),
        ("new ArrayBuffer(-1)", "Invalid array buffer length"),
        ("new Uint8Array(-1)", "Invalid typed array length: -1"),
        ("BigInt('x')", "Cannot convert x to a BigInt"),
        ("new RegExp('a', 'gg')", "Invalid flags supplied to RegExp constructor 'gg'"),
    ] {
        let src = format!("try {{ eval({src:?}); 'sin error' }} catch (e) {{ e.message }}");
        assert_eq!(common::ev(&src), want, "{src}");
    }
}

/// Lo congelado o sellado sigue siendolo (tambien desde un sitio ya calentado sin congelar), y
/// `Object.assign` copia lo que hay en cada momento aunque un setter cambie el origen.
#[test]
fn congelar_y_asignar_sin_cambiar_lo_que_se_ve() {
    let casos: &[(&str, &str)] = &[
        (
            "const o = Object.freeze({ a: 1, get b() { return 2 }, [Symbol.for('s')]: 3 }); o.a = 9; delete o.a; o.z = 1; \
             JSON.stringify([Object.isFrozen(o), o.a, o.b, o.z, o[Symbol.for('s')], Object.values(Object.getOwnPropertyDescriptors(o)).map(d => [d.writable, d.configurable, d.enumerable]), Object.keys(o)])",
            "[true,1,2,null,3,[[false,false,true],[null,false,true]],[\"a\",\"b\"]]",
        ),
        (
            "const o = Object.seal({ a: 1 }); o.a = 9; delete o.a; [Object.isSealed(o), Object.isFrozen(o), o.a, Object.isFrozen(Object.freeze(o))].join()",
            "true,false,9,true",
        ),
        (
            "const o = Object.freeze({ a: 1, get g() { return 1 }, f() {} }); const err = f => { try { f(); return 'si' } catch (e) { return e.constructor.name } }; \
             [err(() => Object.defineProperty(o, 'a', { value: 2 })), err(() => Object.defineProperty(o, 'a', { value: 1 })), err(() => Object.defineProperty(o, 'a', { writable: true })), \
             err(() => Object.defineProperty(o, 'g', { get: () => 2 })), err(() => Object.defineProperty(o, 'n', { value: 1 })), err(() => (() => { 'use strict'; o.a = 2 })()), \
             err(() => (() => { 'use strict'; delete o.a })()), err(() => Reflect.setPrototypeOf(o, null)), Reflect.defineProperty(o, 0, { value: 1 }), Reflect.deleteProperty(o, 'g'), o.a, o.g].join()",
            "TypeError,si,TypeError,TypeError,TypeError,TypeError,TypeError,si,false,false,1,1",
        ),
        (
            // Indices sueltos y arrays con huecos siguen la via general.
            "const o = Object.freeze({ 0: 'a', x: 1, 5: 'b' }); const h = Object.freeze([1, , 3]); o[0] = 0; o.x = 0; o[1] = 0; h[0] = 9; h[1] = 9; h.length = 0; \
             [Object.isFrozen(o), Object.isFrozen(h), o[0], o[1], o.x, h[0], h[1], 1 in h, h.length, Reflect.deleteProperty(h, 0), Reflect.defineProperty(h, 1, { value: 2 })].join()",
            "true,true,a,,1,1,,false,3,false,false",
        ),
        (
            // Un sitio de escritura y lectura calentado con objetos sin congelar no escribe en el congelado.
            "const make = () => ({ a: 1, b: 2 }); const set = o => { o.a = 7; return o.a }; const list = []; for (let i = 0; i < 200; i++) list.push(set(make())); \
             const f = Object.freeze(make()), s = Object.seal(make()), free = make(); const r = []; for (let i = 0; i < 200; i++) { set(f); set(s); set(free) } \
             for (let i = 0; i < 200; i++) set(Object.freeze(make())); const later = make(); set(later); const own = make(); set(own); Object.freeze(own); own.a = 100; \
             [f.a, f.b, s.a, free.a, later.a, own.a, Object.isFrozen(free), Object.isFrozen(f)].join()",
            "1,2,7,7,7,7,false,true",
        ),
        (
            // Congelado y sin extender comparten forma con uno extensible: un sitio que anade no cuela en ellos.
            "const make = () => Object.defineProperty({}, 'a', { value: 1, enumerable: true }); const add = o => { o.b = 2; return o.b }; for (let i = 0; i < 200; i++) add(make()); \
             [add(Object.freeze({ a: 1 })), add(Object.preventExtensions(make())), add(make())].join()",
            ",,2",
        ),
        (
            "const proto = Object.freeze({ a: 1 }); const child = Object.create(proto); const set = o => { o.a = 5; return o.a }; const warm = []; for (let i = 0; i < 200; i++) warm.push(set({ a: 0 })); \
             [set(child), proto.a, Object.keys(child).length].join()",
            "1,1,0",
        ),
        (
            "const o = {}; Object.freeze(o); const p = Object.freeze({ a: 1 }); Object.freeze(p); [Object.isFrozen(o), Object.isFrozen(p), p.a].join()",
            "true,true,1",
        ),
        (
            // Un setter del destino cambia el origen a mitad de la copia.
            "const from = { a: 1, b: 2, c: 3, d: 4 }; const to = { set a(v) { from.b = 20; delete from.c; from.e = 5; Object.defineProperty(from, 'd', { enumerable: false }) } }; \
             Object.assign(to, from); [to.b, to.c, to.d, to.e, Object.keys(to)].join()",
            "20,,,,a,b",
        ),
        ("const s = Symbol(); const t = Object.assign({ x: 0 }, { a: 1, [s]: 2 }, null, { a: 3 }); [t.x, t.a, t[s], Object.keys(t)].join()", "0,3,2,x,a"),
        ("const from = { a: 1, b: 2 }; const to = { set a(v) { for (let i = 0; i < 100000; i++) ({ i }); from.b = 7 } }; Object.assign(to, from).b", "7"),
        ("Object.assign({}, Math).PI === undefined && Object.keys(Object.assign({}, { __proto__: null, k: 1 })).join()", "k"),
    ];
    for (src, want) in casos {
        assert_eq!(common::ev(src), *want, "{src}");
    }
}

/// Congelar o sellar no pasa el objeto a diccionario, que ocupaba cientos de bytes por objeto.
#[test]
fn congelar_no_ocupa_memoria_por_objeto() {
    for how in ["freeze", "seal"] {
        let mut rt = common::runtime();
        rt.eval("var keep = Array.from({ length: 2000 }, () => ({ a: 1, b() {}, get c() { return 2 }, d: 3 }))", "t.js").unwrap();
        rt.collect_garbage();
        let before = rt.memory_usage();
        rt.eval(&format!("for (const o of keep) Object.{how}(o)"), "t.js").unwrap();
        rt.collect_garbage();
        let grown = rt.memory_usage().saturating_sub(before);
        assert!(grown < 2000 * 100, "{how}: {grown}");
    }
}

/// El orden y el filtro de las claves propias, con la lista que ya sale hecha y con la que se
/// junta de indices, nombres y simbolos.
#[test]
fn claves_propias_en_su_orden() {
    let mut rt = common::runtime();
    let src = "const r = [], s = Symbol('s');
        const o = { b: 1, a: 2 }; Object.defineProperty(o, 'oculta', { value: 3 }); o.c = 4; o[s] = 5;
        const nombres = x => { const k = []; for (const n in x) k.push(n); return k.join('.'); };
        r.push(Object.keys(o).join('.'), nombres(o), Object.getOwnPropertyNames(o).join('.'), Reflect.ownKeys(o).length, Object.keys({ ...o }).join('.'));
        const f = function () {}; f.z = 1; f.y = 2; r.push(Object.keys(f).join('.'));
        delete o.b; o.b = 6; r.push(Object.keys(o).join('.'), Object.getOwnPropertyNames(o).join('.'));
        const n = { x: 1, 2: 'dos', 1: 'uno' }; r.push(Object.keys(n).join('.'), Object.getOwnPropertyNames(n).join('.'));
        const a = [7]; a.k = 1; r.push(Object.keys(a).join('.'), Object.getOwnPropertyNames(a).join('.'), Object.getOwnPropertyNames(new String('hi')).join('.'));
        r.push(Object.keys({}).length, Object.getOwnPropertyNames([]).join('.'));
        r.join()";
    assert_eq!(common::ev_in(&mut rt, src), "b.a.c,b.a.c,b.a.oculta.c,5,b.a.c,z.y,a.c.b,a.oculta.c.b,1.2.x,1.2.x,0.k,0.length.k,0.1.length,0,length");
}
