//! Recolector: estres en cada punto seguro, ciclos, debilidad, raices y limites.
#![forbid(unsafe_code)]

mod common;
use common::{ev_in, runtime};
use sillar_js::{ClassBuilder, Limits, Runtime, Value};
use std::cell::RefCell;
use std::rc::Rc;

fn stress(src: &str) -> String {
    let mut rt = runtime();
    rt.set_gc_stress(true);
    let r = ev_in(&mut rt, src);
    assert!(rt.gc_count() > 2, "no se ha estresado el GC: {}", rt.gc_count());
    r
}

#[test]
fn estres_por_areas() {
    let cases = [
        ("var o = {}; for (var i = 0; i < 50; i++) o['k' + i] = {v: [i, 'x' + i]}; var s = 0; for (var k in o) s += o[k].v[0]; s", "1225"),
        (
            "class A { #p = {a: 1}; get p() { return this.#p.a } static make() { return new A } } var r = 0; for (var i = 0; i < 20; i++) r += A.make().p; r",
            "20",
        ),
        ("function* g(n) { for (let i = 0; i < n; i++) yield {i} } var s = 0; for (const {i} of g(30)) s += i; s", "435"),
        (
            "var fs = []; for (let i = 0; i < 20; i++) { let o = {i}; fs.push(() => o.i) } fs.map(f => f()).join()",
            "0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19",
        ),
        ("var s = ''; for (var i = 0; i < 200; i++) s += 'abc' + i; s.length", "1090"),
        ("[5, 3, 8, 1, 9, 2, 7].map(x => ({x})).sort((a, b) => a.x - b.x).map(o => o.x).join('')", "1235789"),
        ("'a1b2c3'.replace(/\\d/g, m => ({v: m + m}).v)", "a11b22c33"),
        ("JSON.stringify(JSON.parse('{\"a\":[1,{\"b\":\"c\"}],\"d\":{\"e\":[]}}', (k, v) => v))", "{\"a\":[1,{\"b\":\"c\"}],\"d\":{\"e\":[]}}"),
        ("var m = new Map(); for (var i = 0; i < 60; i++) m.set('k' + i, {i}); var t = 0; for (var [k, v] of m) t += v.i; t", "1770"),
        ("var p = new Proxy({}, {get: (t, k) => ({k}).k + '!'}); var r = ''; for (var i = 0; i < 10; i++) r += p['a' + i]; r.length", "30"),
        ("var t = (s, ...v) => s.raw.concat(v).join(); var r; for (var i = 0; i < 5; i++) r = t`a${{toString: () => 'z' + i}}b`; r", "a,b,z4"),
        ("var r = 0; for (var i = 0; i < 15; i++) { try { throw {v: i} } catch ({v}) { r += v } finally { r += ({o: 1}).o } } r", "120"),
        ("Array.from(new Set([1, 2, 3].map(String)), x => x + x).join()", "11,22,33"),
        ("(2n ** 200n).toString().length + [1n, 2n, 3n].reduce((a, b) => a * 10n + b).toString()", "61123"),
        ("eval('var q = {a: [1, 2]}; q.a.map(x => eval(\"x * 2\")).join()')", "2,4"),
    ];
    for (src, want) in cases {
        assert_eq!(stress(src), want, "{src}");
    }
}

#[test]
fn estres_promesas() {
    let mut rt = runtime();
    rt.set_gc_stress(true);
    rt.eval(
        "var log = []; async function* ag() { for (let i = 0; i < 5; i++) { await {then(r) { r({i}) }}; yield {v: 'v' + i} } }
         (async () => { for await (const {v} of ag()) log.push(v); log.push((await Promise.all([1, 2].map(async x => ({x})))).map(o => o.x).join('+')) })()",
        "t.js",
    )
    .unwrap();
    rt.run_microtasks().unwrap();
    assert_eq!(ev_in(&mut rt, "log.join()"), "v0,v1,v2,v3,v4,1+2");
}

#[test]
fn ciclos_y_memoria_estable() {
    let mut rt = runtime();
    rt.eval("function ciclo() { var a = {}, b = {a}; a.b = b; a.f = () => b; return a }", "t.js").unwrap();
    rt.collect_garbage();
    let base = rt.memory_usage();
    rt.eval("for (var i = 0; i < 200000; i++) ciclo()", "t.js").unwrap();
    rt.collect_garbage();
    let after = rt.memory_usage();
    assert!(rt.gc_count() > 3);
    assert!(after < base + 64 * 1024, "fuga: {base} -> {after}");
}

/// Los BigInt se sueltan en las recolecciones menores, como las cadenas.
#[test]
fn bigint_de_vida_corta_se_sueltan() {
    let mut rt = runtime();
    rt.eval("var x = 0n; for (var i = 0; i < 200000; i++) x = BigInt(i) + 1n", "t.js").unwrap();
    let vivos = rt.heap_stats().bigints.0;
    assert!(rt.gc_count() > 2);
    assert!(vivos < 40_000, "{vivos} BigInt sin soltar");
    assert_eq!(ev_in(&mut rt, "x"), "200000");
}

/// Lo que un BigInt nuevo guarda en algo viejo sobrevive a las menores: ranuras, celdas,
/// elementos, claves y valores de `Map`, `WeakMap` y constantes de funciones aplazadas.
#[test]
fn bigint_nuevo_en_lo_viejo() {
    let src = "var o = {v: 0n}, a = [0n], m = new Map(), w = new WeakMap(), k = {};
        var set, get; (function () { var c = 0n; set = v => { c = v }; get = () => c })();
        function tarde() { return 123456789012345678901234567890n }
        for (var i = 0n; i < 40n; i++) { o.v = i << 70n; a[0] = i << 80n; m.set(i + 1n, i << 90n); w.set(k, i << 100n); set(i << 300n); for (var j = 0; j < 5; j++) ({j}) }
        [o.v === 39n << 70n, a[0] === 39n << 80n, m.get(40n) === 39n << 90n, m.get(1n), w.get(k) === 39n << 100n, get() === 39n << 300n, tarde()].join()";
    assert_eq!(stress(src), "true,true,true,0,true,true,123456789012345678901234567890");
}

#[test]
fn colecciones_debiles() {
    let mut rt = runtime();
    rt.eval("var w = new WeakMap(), viva = {}; w.set(viva, {v: 1}); var r; (function () { var k = {}; w.set(k, k); r = new WeakRef(k) })(); var c = {}; (function () { var k2 = {}; w.set(c, k2); w.set(k2, 'fin') })()", "t.js").unwrap();
    rt.collect_garbage();
    assert_eq!(ev_in(&mut rt, "typeof r.deref() + w.get(viva).v + w.get(w.get(c))"), "undefined1fin");
}

/// Una menor solo mira de un mapa viejo lo escrito desde la anterior: nada nuevo se pierde. En
/// estres cada menor se comprueba con un marcado completo.
#[test]
fn escrituras_en_colecciones_debiles_viejas_bajo_estres() {
    let src = "var m = new WeakMap(), s = new WeakSet(), k = {}, sym = Symbol('s'), out = [];
        const churn = () => { for (let i = 0; i < 20; i++) ({ i }) };
        churn();
        m.set(k, { t: 'valor' }); churn(); out.push(m.get(k).t);
        const k2 = {}; m.set(k2, { t: 'clave' }); s.add(k2); churn(); out.push(m.get(k2).t, s.has(k2));
        m.set(sym, { t: 'simbolo' }); churn(); out.push(m.get(sym).t);
        m.set(k, { t: 'a' }); m.set(k, { t: 'b' + 'c'.repeat(20) }); churn(); out.push(m.get(k).t.slice(0, 2));
        const k3 = {}, k4 = {}; m.getOrInsert(k3, { t: 'dado' }); m.getOrInsertComputed(k4, () => { churn(); return { t: 'calculado' } });
        churn(); out.push(m.get(k3).t, m.get(k4).t);
        const de = new WeakMap([[{}, 1], [k, { t: 'lista' }]]); churn(); de.set(k2, { t: 'otra' }); churn(); out.push(de.get(k).t, de.get(k2).t);
        out.join()";
    assert_eq!(stress(src), "valor,clave,true,simbolo,bc,dado,calculado,lista,otra");
}

/// En estres lo escrito suele haber pasado ya a viejo cuando se escribe: aqui es nuevo. Y los
/// huecos se reutilizan, y se escribe mas de lo que se anota entre dos recolecciones (entonces la
/// menor vuelve a mirar el mapa entero, y la siguiente ya no).
#[test]
fn escrituras_en_un_mapa_viejo() {
    // En estres se recoge en cada punto seguro: ni hace falta crear tanto para que haya recoleccion
    // ni se puede escribir mas de lo que se anota entre dos.
    let (churn, writes) = if std::env::var_os("SILLAR_JS_ESTRES").is_some() { (500, 700) } else { (200_000, 70_000) };
    let mut rt = runtime();
    let setup = format!(
        "var m = new WeakMap(), s = new WeakSet(), k = {{}}, sym = Symbol('s'), keys = []; for (let i = 0; i < 100; i++) keys.push({{}});
         function churn() {{ for (let i = 0; i < {churn}; i++) ({{ i }}) }}"
    );
    rt.eval(&setup, "t.js").unwrap();
    rt.collect_garbage();
    let mut run = |src: &str| {
        let before = rt.gc_count();
        let r = ev_in(&mut rt, src);
        assert!(rt.gc_count() > before, "no ha habido recoleccion: {src}");
        r
    };
    assert_eq!(run("m.set(k, { t: 'valor' }); churn(); m.get(k).t"), "valor");
    assert_eq!(run("var k2 = {}; m.set(k2, { t: 'clave' }); s.add(k2); churn(); [m.get(k2).t, s.has(k2)].join()"), "clave,true");
    assert_eq!(run("m.set(sym, { t: 'simbolo' }); churn(); m.get(sym).t"), "simbolo");
    assert_eq!(run("m.set(k, { t: 'a' }); m.set(k, { t: 'b' }); churn(); m.get(k).t"), "b");
    assert_eq!(
        run("m.getOrInsert(keys[2], { t: 'dado' }); m.getOrInsertComputed(keys[3], () => ({ t: 'calculado' })); churn(); m.get(keys[2]).t + m.get(keys[3]).t"),
        "dadocalculado"
    );
    assert_eq!(
        run(&format!(
            "for (let i = 0; i < {writes}; i++) m.set(keys[i % 100], i); m.set(keys[0], {{ t: 'tope' }}); churn(); m.get(keys[0]).t + m.get(keys[99])"
        )),
        format!("tope{}", writes - 1)
    );
    assert_eq!(run("m.set(keys[1], { t: 'despues' }); churn(); m.get(keys[1]).t"), "despues");
    // Escrita, borrada y muerta: quien ocupe su hueco no esta en el mapa.
    assert_eq!(
        run(&format!(
            "(() => {{ const d = {{}}; m.set(d, 1); m.delete(d) }})(); churn(); var n = []; for (let i = 0; i < {churn}; i++) n.push({{}}); n.some(o => m.has(o))"
        )),
        "false"
    );
}

/// La baja por testigo: varias celdas por testigo, sin retenerlo, y quien ocupe el hueco de un
/// testigo muerto no da de baja nada ajeno.
#[test]
fn baja_de_finalizadores() {
    let src = "var log = [], fr = new FinalizationRegistry(v => log.push(v)), a = {}, b = {}, out = [];
        // Los objetivos viven hasta despues de las bajas: un valor ya pendiente no se da de baja.
        var keep = [], o = () => (keep.push({}), keep.at(-1));
        for (let i = 0; i < 40; i++) fr.register(o(), 'v' + i, i % 4 == 0 ? a : i % 4 == 1 ? b : {});
        fr.register(o(), 'sin');
        const t = Symbol('t'), vivo = {}; fr.register(vivo, 'vivo', t);
        out.push(fr.unregister(a), fr.unregister(a), fr.unregister({}), fr.unregister(t), fr.unregister(t));
        fr.register(o(), 'otra', a); out.push(fr.unregister(a));
        keep = null;
        var w = (() => { const k = {}; fr.register(vivo, 'de k', k); return new WeakRef(k) })();
        out.join()";
    for stressed in [false, true] {
        let mut rt = runtime();
        rt.set_gc_stress(stressed);
        assert_eq!(ev_in(&mut rt, src), "true,false,false,true,false,true", "estres {stressed}");
        rt.run_microtasks().unwrap();
        rt.collect_garbage();
        rt.run_microtasks().unwrap();
        // El testigo de `de k` ha muerto: su hueco lo puede tener ya otro objeto.
        let r = "const n = []; for (let i = 0; i < 2000; i++) n.push({}); [typeof w.deref(), n.some(o => fr.unregister(o)), log.length, log.includes('v0'), log.includes('v1'), log.includes('sin'), log.includes('vivo')].join()";
        assert_eq!(ev_in(&mut rt, r), "undefined,false,31,false,true,true,false", "estres {stressed}");
    }
}

/// Con la baja por indice, el orden de las limpiezas sigue siendo el de las altas.
#[test]
fn bajas_alternas_y_limpiezas_en_orden() {
    let mut rt = runtime();
    rt.eval(
        "var log = [], fr = new FinalizationRegistry(v => log.push(v)), tokens = [], keep = [];
         for (let i = 0; i < 20000; i++) { tokens.push({}); keep.push({}); fr.register(keep[i], i, tokens[i]) }
         for (let i = 0; i < 20000; i++) if (i % 1000 != 7) fr.unregister(tokens[i]);
         keep = null;",
        "t.js",
    )
    .unwrap();
    rt.collect_garbage();
    rt.run_microtasks().unwrap();
    assert_eq!(ev_in(&mut rt, "log.length + ':' + log.slice(0, 3).join() + ':' + tokens.filter(t => fr.unregister(t)).length"), "20:7,1007,2007:0");
}

/// Los trozos grandes comparten la memoria de la cadena entera: se leen, se comparan y sirven de
/// clave como copias, y siguen ahi cuando ella se suelta.
#[test]
fn trozos_de_cadenas_grandes() {
    let src = r"
        const out = [], latin = 'abc dé '.repeat(200), wide = '€' + latin + '\u{1F600}' + latin;
        const same = (a, b) => { const m = new Map([[b, 1]]); let hit = false; switch (a) { case b: hit = true } return a === b && a.length === b.length && m.get(a) === 1 && ({ [b]: 1 })[a] === 1 && hit && a.localeCompare(b) === 0 };
        const copy = (s, a, b) => Array.from({ length: b - a }, (_, i) => s[a + i]).join('');
        for (const s of [latin, wide]) {
            for (const [a, b] of [[1, s.length], [0, s.length - 1], [7, s.length - 7], [300, s.length], [0, 1300]]) {
                const c = s.slice(a, b), d = c.slice(3, -3), e = d.substring(5, d.length - 5).substr(2, d.length - 20);
                out.push(same(c, copy(s, a, b)) && same(d, copy(s, a + 3, b - 3)) && e === d.substring(7, d.length - 5 - 0).slice(0, e.length));
                out.push((c + d).length === c.length + d.length && (c + d).slice(c.length) === d && c.indexOf(d) === 3);
            }
        }
        // La pareja de sustitutos partida por el borde.
        const at = wide.indexOf('\u{1F600}'), left = wide.slice(0, at + 1), right = wide.slice(at + 1);
        out.push(left.charCodeAt(at) === 0xD83D, left.codePointAt(at) === 0xD83D, right.charCodeAt(0) === 0xDE00, left + right === wide);
        out.push(('  ' + latin + '  ').trim() === latin.trim(), ('x,' + latin).split(',')[1] === latin, latin.match(/c[^]*/)[0] === latin.slice(2), /(d[^]*)/.exec(wide)[1] === wide.slice(wide.indexOf('d')));
        // La entera se suelta y el trozo sigue.
        let big = 'kv;'.repeat(400), cut = big.slice(3); big = null;
        for (let i = 0; i < 3000; i++) ({ s: 'x'.repeat(100) + i });
        out.push(cut === 'kv;'.repeat(399));
        out.filter(v => v !== true).length + '/' + out.length";
    for stressed in [false, true] {
        let mut rt = runtime();
        rt.set_gc_stress(stressed);
        assert_eq!(ev_in(&mut rt, src), "0/29", "estres {stressed}");
    }
}

/// Un trozo cuenta como si fuera una copia: la entera, soltada, nunca pesa mas del doble.
#[test]
fn un_trozo_cuenta_al_menos_la_mitad_de_lo_que_retiene() {
    let mut rt = runtime();
    rt.collect_garbage();
    let base = rt.memory_usage();
    rt.eval("var cut = (() => { const s = 'a'.repeat(1 << 20); s.charCodeAt(0); return s.slice(0, (1 << 19) + 1) })()", "t.js").unwrap();
    rt.collect_garbage();
    let used = rt.memory_usage() - base;
    assert!(((1 << 19)..(3 << 19)).contains(&used), "{used}");
}

/// Sin completa de por medio: la menor que suelta la entera ya cuenta el trozo.
#[test]
fn un_trozo_cuenta_tras_una_menor() {
    let mut rt = runtime();
    rt.collect_garbage();
    let base = rt.memory_usage();
    let churn = "for (let i = 0; i < 40000; i++) ({ i })";
    rt.eval("var big = 'a'.repeat(1 << 20); big.charCodeAt(0)", "t.js").unwrap();
    rt.eval(churn, "t.js").unwrap();
    let count = rt.gc_count();
    rt.eval("var cut = big.slice(0, (1 << 19) + 1); big = null", "t.js").unwrap();
    rt.eval(churn, "t.js").unwrap();
    assert!(rt.gc_count() > count);
    let used = rt.memory_usage() - base;
    assert!(used >= 1 << 19, "{used}");
}

/// Los trozos no piden memoria: cortar mil veces una cadena larga apenas recoge (antes, una vez
/// cada pocos cortes).
#[test]
fn cortar_una_cadena_larga_no_dispara_recogidas() {
    let mut rt = runtime();
    rt.eval("var s = 'a'.repeat(1 << 22); s.charCodeAt(0)", "t.js").unwrap();
    rt.collect_garbage();
    let count = rt.gc_count();
    assert_eq!(ev_in(&mut rt, "let n = 0; for (; n < 1000; n++) s = s.slice(10); s.length"), "4184304");
    // En estres se recoge en cada punto seguro, pida memoria o no: la cuenta no dice nada.
    let stress = std::env::var_os("SILLAR_JS_ESTRES").is_some();
    assert!(stress || rt.gc_count() - count < 4, "{}", rt.gc_count() - count);
}

/// Ir comiendose una cadena desde un extremo, de las maneras habituales.
#[test]
fn comerse_una_cadena_trozo_a_trozo() {
    let mut rt = runtime();
    let src = r"const N = 100000, out = [];
        for (const unit of ['abcdefghi ', 'abcdefgh€ ']) {
            const text = unit.repeat(N / 10);
            let s = text, n = 0; while (s.length) { n += s.charCodeAt(0) === 97; s = s.slice(10) } out.push(n);
            s = text; n = 0; while (s.length) { n += s.charCodeAt(s.length - 1) === 32; s = s.slice(0, -10) } out.push(n);
            s = text; n = 0; while (s.length) { n += s[0] === 'a'; s = s.substring(10) } out.push(n);
            const re = /^\s*(\S+)\s*/; s = text; n = 0; let m; while ((m = re.exec(s))) { n += m[1].length; s = s.slice(m[0].length) } out.push(n);
        }
        out.join()";
    assert_eq!(ev_in(&mut rt, src), "10000,10000,10000,90000,10000,10000,10000,90000");
}

#[test]
fn raices_y_finalizadores() {
    let mut rt = Runtime::new(Limits::default());
    let dead: Rc<RefCell<Vec<u64>>> = Rc::default();
    let d = dead.clone();
    let c = rt.register_class(ClassBuilder::new("Nodo").finalizer(move |x| d.borrow_mut().push(x)));
    let a = rt.new_host_object(c, 1);
    let ra = rt.root(a);
    rt.new_host_object(c, 2);
    rt.collect_garbage();
    assert_eq!(*dead.borrow(), [2]);
    assert_eq!(rt.host_data(ra.get(&rt)).map(|x| x.1), Some(1));
    drop(ra);
    rt.collect_garbage();
    assert_eq!(*dead.borrow(), [2, 1]);
    rt.new_host_object(c, 3);
    // Muchas raices: los huecos se reutilizan y los valores no se mezclan.
    let rs: Vec<_> = (0..1000)
        .map(|i| {
            let s = rt.string(&format!("valor {i}")).unwrap();
            rt.root(s)
        })
        .collect();
    rt.collect_garbage();
    for (i, r) in rs.iter().enumerate() {
        let v = r.get(&rt);
        assert_eq!(rt.value_to_string(v).unwrap(), format!("valor {i}"));
    }
    drop(rt);
    assert_eq!(*dead.borrow(), [2, 1, 3]);
}

#[test]
fn valores_del_anfitrion_bajo_estres() {
    let mut rt = runtime();
    rt.set_gc_stress(true);
    rt.register_function("crea", 1, |rt, c| {
        let o = rt.object();
        let s = rt.string("texto largo que no cabe en la celda").unwrap();
        let r = rt.call_raw(c.arg(0), Value::UNDEFINED, &[])?;
        rt.set_property(o, "s", s).map_err(|e| e.value)?;
        rt.set_property(o, "r", r).map_err(|e| e.value)?;
        Ok(o)
    });
    assert_eq!(
        ev_in(
            &mut rt,
            "var r = ''; for (var i = 0; i < 20; i++) { var o = crea(() => { var x = []; for (var j = 0; j < 5; j++) x.push({j}); return x }); r += o.s.length + o.r.length } r"
        ),
        "40".repeat(20)
    );
}

/// Cada script agota la memoria antes de terminar. Sin presupuesto de tiempo: con la maquina
/// cargada, el tiempo se acabaria antes que la memoria. Solo un vigilante muy holgado corta si un
/// script se cuelga sin llegar al limite (eso ya es un fallo, no un caso lento).
#[test]
fn limite_de_memoria() {
    let mut rt = Runtime::new(Limits { heap_bytes: 8 << 20, ..Limits::default() });
    let (done, wait) = std::sync::mpsc::channel::<()>();
    let guard = rt.interrupt_handle();
    let watchdog = std::thread::spawn(move || {
        if wait.recv_timeout(std::time::Duration::from_secs(600)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            guard.interrupt();
        }
    });
    for src in [
        "var a = []; for (;;) a.push({})",
        "var s = 'x'; for (;;) s += s + 'y'",
        "var a = []; for (;;) a.push('abc'.repeat(1000))",
        "var m = new Map(); for (var i = 0;; i++) m.set(i, i)",
        "new Uint8Array(1 << 30)",
        "new Array(1e9).fill(0)",
        "var o = {}; for (var i = 0;; i++) o['k' + i] = i",
        "Array.from({length: 1e9})",
        "'a'.padStart(2 ** 28)",
        "var f = []; for (;;) f.push(() => f)",
        "JSON.stringify(Array(1e8))",
        "var a = [1]; for (;;) a = a.concat(a)",
    ] {
        let e = rt.eval(src, "m.js").unwrap_err();
        assert_eq!(e.name, "RangeError", "{src}: {e}");
        // Tras soltar los datos el runtime sigue siendo util.
        if let Err(e) = rt.eval("a = s = m = o = f = undefined", "m.js") {
            panic!("{src}: {e}; {} bytes", rt.memory_usage());
        }
        rt.collect_garbage();
        assert!(rt.memory_usage() < 2 << 20, "{src}: {}", rt.memory_usage());
        let v = rt.eval("[1, 2, 3].map(x => x * 2).join()", "m.js").unwrap();
        assert_eq!(rt.value_to_string(v).unwrap(), "2,4,6");
    }
    drop(done);
    watchdog.join().unwrap();
}

/// Recorrer un iterable desde una funcion nativa solo retiene los valores: los objetos resultado de
/// cada paso se sueltan. Cada recorrido cabe en 8 MB; reteniendolos, ninguno.
#[test]
fn recorrer_no_retiene_los_resultados() {
    let mut rt = Runtime::new(Limits { heap_bytes: 8 << 20, ..Limits::default() });
    rt.eval(
        "var S = 'x'.repeat(200000); var it = n => ({ [Symbol.iterator]() { let i = 0;
         return { next: () => ({ value: i++ & 255, done: i > n }) }; } })",
        "m.js",
    )
    .unwrap();
    for (src, want) in [
        ("Uint8Array.from(S, c => c.charCodeAt(0)).length", "200000"),
        ("Array.from(S).length", "200000"),
        ("[...S].length", "200000"),
        ("new Uint8Array([...S]).length", "200000"),
        ("new Set(S).size", "1"),
        ("Uint8Array.from(it(200000)).length", "200000"),
        ("Array.from(it(200000)).length", "200000"),
        ("new Uint8Array(it(200000)).length", "200000"),
        ("Iterator.from(it(200000)).drop(199999).toArray().length", "1"),
        ("Uint8Array.from({ length: 200000 }, (_, i) => 'a' + i).length", "200000"),
        // Callbacks de cuerpo recto: su basura tambien se recoge entre llamada y llamada.
        ("S.split('').forEach(c => c + c + c + c); 1", "1"),
        ("Array.from(S, c => (c + c + c + c + c + c + c + c).length).length", "200000"),
    ] {
        let v = rt.eval(src, "m.js").unwrap_or_else(|e| panic!("{src}: {e}"));
        assert_eq!(rt.value_to_string(v).unwrap(), want, "{src}");
        rt.collect_garbage();
    }
}

/// El texto de `JSON.stringify` cuenta para el limite mientras se escribe: falla al llenarlo, no
/// tras escribir cientos de MB hasta el tope de longitud de las cadenas.
#[test]
fn json_stringify_cuenta_lo_escrito() {
    let mut rt = Runtime::new(Limits { heap_bytes: 8 << 20, ..Limits::default() });
    let e = rt.eval("JSON.stringify(Array(1e8))", "m.js").unwrap_err();
    assert_eq!((e.name.as_str(), e.message.as_str()), ("RangeError", "Out of memory"));
    let v = rt.eval("JSON.stringify(Array(1e5)).length", "m.js").unwrap();
    assert_eq!(rt.value_to_string(v).unwrap(), "500001");
}

/// Compactar a peticion no mueve nada vivo: ni objetos, ni cadenas, ni formas, ni codigo.
#[test]
fn compactar_conserva_lo_vivo() {
    let mut rt = Runtime::new(Limits::default());
    rt.eval(
        "var vivos = [], s = Symbol('x'), grande = {}; \
         for (let i = 0; i < 40; i++) grande['campo' + i] = i; \
         function perezosa(a) { return () => a + '\u{f1}\u{20ac}' } \
         (() => { for (let i = 0; i < 100000; i++) { const o = { i, t: 'texto' + i, [s]: i, f: () => i }; if (i % 997 == 0) vivos.push(o) } })()",
        "a.js",
    )
    .unwrap();
    let before = rt.memory_usage();
    for round in 0..3 {
        rt.collect_garbage();
        // Lo nuevo ocupa los huecos que quedaron.
        let src = format!(
            "(() => {{ for (let i = 0; i < 20000; i++) ({{ a: i, b: 'n' + i + '{round}' }}); \
              if (grande.campo39 !== 39 || 'campo40' in grande) return 'forma'; \
              if (perezosa('a')() !== 'a\\u00f1\\u20ac') return 'codigo'; \
              return vivos.length + ':' + vivos.every((o, k) => o.i === k * 997 && o.t === 'texto' + o.i && o[s] === o.i && o.f() === o.i) }})()"
        );
        let v = rt.eval(&src, "b.js").unwrap();
        assert_eq!(rt.value_to_string(v).unwrap(), "101:true");
    }
    rt.collect_garbage();
    assert!(rt.memory_usage() < before / 2, "{before} -> {}", rt.memory_usage());
}

/// El fuente se guarda por bloques: `toString` y la compilacion perezosa cruzan sus limites.
#[test]
fn fuente_por_bloques() {
    let mut rt = Runtime::new(Limits::default());
    for pad in [0, 4070, 4080, 4090, 4095, 8180] {
        let src = format!(
            "/*{}*/function f(a) {{ return a + 'ñandú €{}' }} var t = f.toString(); t.length + '|' + f('x').length + '|' + eval('(' + t + ')')('x').slice(0, 8)",
            "x".repeat(pad),
            "y".repeat(9000)
        );
        let v = rt.eval(&src, "c.js").unwrap();
        assert_eq!(rt.value_to_string(v).unwrap(), format!("{}|{}|xñandú €", 9000 + 38, 9000 + 8), "{pad}");
    }
}

#[test]
fn finalization_registry_limpia_tras_recoger() {
    // Lo usan aplicaciones de Angular (la portada de Ryanair no arrancaba sin el).
    let mut rt = runtime();
    rt.eval(
        "var log = [], viva = {}; var fr = new FinalizationRegistry(v => log.push(v));
         (function () { fr.register({}, 'uno'); fr.register({}, 'dos', viva); fr.register(viva, 'viva', viva); const t = {}; fr.register({}, 'tres', t); fr.unregister(t); })();",
        "t.js",
    )
    .unwrap();
    rt.collect_garbage();
    rt.run_microtasks().unwrap();
    assert_eq!(ev_in(&mut rt, "log.sort().join()"), "dos,uno");
    // El testigo sigue vivo: se puede retirar lo que queda; el objetivo vivo nunca se limpia.
    assert_eq!(ev_in(&mut rt, "fr.unregister(viva) + ',' + fr.unregister(viva)"), "true,false");
    rt.collect_garbage();
    rt.run_microtasks().unwrap();
    assert_eq!(ev_in(&mut rt, "log.length"), "2");
    assert_eq!(ev_in(&mut rt, "try { fr.register(viva, viva) } catch (e) { e.name }"), "TypeError");
}

/// Recolector generacional: objetos viejos que pasan a guardar valores nuevos por cada via de
/// escritura. En estres cada menor se comprueba con un marcado completo (un fallo de la
/// barrera de escritura hace que la verificacion pare la prueba).
#[test]
fn generaciones_y_barreras() {
    // `viejo` sobrevive a varias recolecciones antes de recibir valores nuevos.
    let pre = "var viejo = { a: null, arr: [], m: new Map(), s: new Set(), w: new WeakMap() }; for (var i = 0; i < 30; i++) ({ basura: [i] });\n";
    let cases = [
        // Propiedades: existente, nueva (transicion) y en diccionario.
        ("for (var i = 0; i < 30; i++) viejo.a = { i }; viejo.a.i", "29"),
        ("for (var i = 0; i < 30; i++) viejo['n' + i] = { i }; viejo.n7.i + viejo.n29.i", "36"),
        ("for (var i = 0; i < 120; i++) viejo['d' + i] = 0; delete viejo.d0; for (var i = 0; i < 20; i++) viejo['e' + i] = [i]; viejo.e19[0]", "19"),
        // Elementos: push, escritura y relleno.
        ("for (var i = 0; i < 40; i++) viejo.arr.push({ i }); viejo.arr[3] = { i: 'x' }; viejo.arr.map(o => o.i).join('').length", "70"),
        ("var a = new Array(10); for (var i = 0; i < 10; i++) { ({ g: i }); a[i] = 'v' + i } a.join('')", "v0v1v2v3v4v5v6v7v8v9"),
        // Celdas de clausuras.
        ("var get = (() => { var c = null; return { set: v => { c = v }, get: () => c } })(); for (var i = 0; i < 30; i++) get.set({ i }); get.get().i", "29"),
        // Colecciones.
        (
            "for (var i = 0; i < 30; i++) { viejo.m.set('k' + i, { i }); viejo.s.add({ i }) } var t = 0; viejo.m.forEach(v => t += v.i); viejo.s.forEach(v => t += v.i); t",
            "870",
        ),
        // Efemerones: clave vieja con valor nuevo; clave nueva viva.
        (
            "var k = viejo.arr; for (var i = 0; i < 30; i++) viejo.w.set(k, { i }); var ks = []; for (var i = 0; i < 10; i++) { var o = {}; ks.push(o); viejo.w.set(o, [i]) } viejo.w.get(k).i + ks.map(o => viejo.w.get(o)[0]).join('')",
            "290123456789",
        ),
        // Generadores suspendidos que guardan registros nuevos.
        ("function* g() { var x; while (true) x = yield x } var it = g(); it.next(); var r; for (var i = 0; i < 30; i++) r = it.next({ i }).value; r.i", "29"),
        // Metodos, campos y metodos privados de clases (sin objeto intermedio).
        (
            "var C; for (var i = 0; i < 5; i++) { C = class { #m() { return 'p' + i } f = [i]; m() { return super.toString !== undefined } q() { return this.#m() } } } var c = new C; [c.f[0], c.m(), c.q()].join()",
            "5,true,p5",
        ),
        // Objetos de plantillas cacheados en el codigo.
        ("var t = s => s; var a = []; for (var i = 0; i < 20; i++) { ({ g: i }); a.push(t`x${i}y`) } a[0] === a[19] && a[0].raw.join('-')", "x-y"),
        // Cadenas nuevas guardadas en objetos viejos (y ropes).
        ("for (var i = 0; i < 30; i++) viejo.str = viejo.str ? viejo.str + i : 's'; viejo.str.length", "50"),
        // WeakRef y FinalizationRegistry con objetivos nuevos.
        (
            "var keep = []; var refs = []; for (var i = 0; i < 20; i++) { var o = { i }; keep.push(o); refs.push(new WeakRef(o)) } refs.every((r, i) => r.deref() && r.deref().i === i)",
            "true",
        ),
    ];
    for (src, want) in cases {
        assert_eq!(stress(&format!("{pre}{src}")), want, "{src}");
    }
}

/// Fuera del estres: las menores liberan lo nuevo y el heap no crece con basura de vida corta.
#[test]
fn menores_liberan_lo_nuevo() {
    let mut rt = runtime();
    ev_in(&mut rt, "var vivo = []; for (var i = 0; i < 2000; i++) vivo.push({ i, s: 'v' + i })");
    rt.collect_garbage();
    let base = rt.memory_usage();
    let gcs = rt.gc_count();
    // En estres global (`SILLAR_JS_ESTRES`), menos vueltas: siguen siendo varias recolecciones.
    let n = if std::env::var_os("SILLAR_JS_ESTRES").is_some() { 20_000 } else { 300_000 };
    let r = ev_in(
        &mut rt,
        &format!("var t = 0; for (var i = 0; i < {n}; i++) {{ var o = {{ i, a: [i, i + 1], s: 'x' + i }}; t += o.a[1] - o.i }} t + vivo.length + vivo[1999].i"),
    );
    assert_eq!(r, (n + 3999).to_string());
    assert!(rt.gc_count() > gcs + 2, "no hubo recolecciones: {}", rt.gc_count() - gcs);
    assert!(rt.memory_usage() < base + (16 << 20), "el heap crecio: {} -> {}", base, rt.memory_usage());
    assert_eq!(ev_in(&mut rt, "vivo.map(o => o.i).reduce((a, b) => a + b) + vivo[5].s"), "1999000v5");
}

/// Un error de memoria no rebaja la cuenta del heap por debajo de lo que de verdad se usa.
#[test]
fn sin_memoria_conserva_la_cuenta() {
    let mut rt = Runtime::new(Limits { heap_bytes: 8 << 20, ..Limits::default() });
    let e = rt.eval("var a = []; for (;;) a.push({ x: [1, 2, 3] })", "m.js").unwrap_err();
    assert_eq!(e.name, "RangeError");
    let used = rt.memory_usage();
    rt.collect_garbage();
    // `a` sigue vivo: tras recolectar, la cuenta exacta no baja de la que habia al fallar.
    assert!(rt.memory_usage() + (1 << 20) >= used, "{} -> {}", used, rt.memory_usage());
    assert!(used > 8 << 20, "la cuenta quedo recortada al limite: {used}");
}

/// Los vectores de ranuras y elementos de lo liberado se guardan para reutilizarlos: los
/// objetos y arrays nuevos que los reciben empiezan vacios, y lo vivo (ciclos, cierres,
/// referencias debiles) no se toca. Muchos a la vez (mas que la reserva) y con estres.
#[test]
fn vectores_reutilizados_entre_recolecciones() {
    for (n, stress, want) in [(60000, false, "0:8572:257147142:51"), (6000, true, "0:858:2573571:5")] {
        let mut rt = runtime();
        rt.set_gc_stress(stress);
        let crear = format!(
            "var keep = [], weaks = [], reg = new FinalizationRegistry(() => {{}}); (function () {{ for (let i = 0; i < {n}; i++) {{ \
             const o = {{ a: i, b: [i, i + 1], c: {{ d: i }} }}; o.self = o; o.c.up = o; const f = () => o.a + o.b[1] - o.c.d - 1; \
             if (i % 1000 === 0) {{ weaks.push(new WeakRef(o)); reg.register(o, i) }} if (i % 7 === 0) keep.push(f) }} }})(); keep.length"
        );
        let mut want_n = want.split(':');
        assert_eq!(ev_in(&mut rt, &crear), want_n.nth(1).unwrap());
        rt.collect_garbage();
        let usar = format!(
            "var bad = 0; for (let i = 0; i < {n}; i++) {{ const o = {{ x: i }}, a = [i], e = []; if (Object.keys(o).length !== 1 || a.length !== 1 || a[0] !== i || e.length || 0 in e) bad++ }} \
             bad + ':' + keep.length + ':' + keep.reduce((s, f) => s + f(), 0) + ':' + weaks.filter(w => w.deref() === undefined).length"
        );
        assert_eq!(ev_in(&mut rt, &usar), want, "estres: {stress}");
    }
}

#[test]
fn enlaces_y_conjuntos_del_anfitrion() {
    let mut rt = runtime();
    let dead: Rc<RefCell<Vec<u64>>> = Rc::default();
    let d = dead.clone();
    let class = rt.register_class(ClassBuilder::new("Nodo").finalizer(move |x| d.borrow_mut().push(x)));
    let owner = rt.new_host_object(class, 1);
    let owner_root = rt.root(owner);
    let set = rt.new_host_set(owner);
    // El enlace del guardian es el conjunto; el de cada miembro, el guardian.
    assert!(rt.set_host_link(owner, set));
    assert_eq!(rt.host_link(owner), set);
    for data in 2..5 {
        let m = rt.new_host_object(class, data);
        assert!(rt.set_host_link(m, owner));
        assert!(rt.host_set_insert(set, m));
    }
    let plain = rt.object();
    assert!(!rt.set_host_link(plain, set), "solo objetos del anfitrion");
    assert!(!rt.host_set_insert(plain, owner), "no es un conjunto");
    assert_eq!(rt.host_link(plain), Value::UNDEFINED);
    // Un miembro nuevo en un conjunto ya viejo lo ve tambien una recoleccion menor.
    rt.collect_garbage();
    let young = rt.new_host_object(class, 5);
    rt.host_set_insert(set, young);
    rt.set_gc_stress(true);
    ev_in(&mut rt, "for (var i = 0; i < 20; i++) ({i});");
    rt.set_gc_stress(false);
    rt.collect_garbage();
    assert!(dead.borrow().is_empty(), "miembros recogidos: {:?}", dead.borrow());
    // El que sale del conjunto muere; los demas salen juntos al vaciarlo.
    assert!(rt.host_set_remove(set, young));
    assert!(!rt.host_set_remove(set, young));
    ev_in(&mut rt, "1");
    rt.collect_garbage();
    assert_eq!(*dead.borrow(), [5]);
    assert_eq!(rt.host_set_take(set).len(), 3);
    assert_eq!(rt.host_set_take(set).len(), 0);
    ev_in(&mut rt, "1");
    rt.collect_garbage();
    let mut gone = dead.borrow().clone();
    gone.sort_unstable();
    assert_eq!(gone, [2, 3, 4, 5]);
    // Sin raiz, el guardian y lo que enlaza se van.
    drop(owner_root);
    ev_in(&mut rt, "1");
    rt.collect_garbage();
    assert!(dead.borrow().contains(&1));
}

#[test]
fn with_pinned_sujeta_lo_suyo_y_vuelve_a_su_altura() {
    let mut rt = runtime();
    let dead: Rc<RefCell<Vec<u64>>> = Rc::default();
    let d = dead.clone();
    let class = rt.register_class(ClassBuilder::new("Nodo").finalizer(move |x| d.borrow_mut().push(x)));
    // Ejecutar algo suelta lo entregado; despues solo la pila sujeta los objetos.
    let collect = |rt: &mut Runtime| {
        rt.set_gc_stress(true);
        ev_in(rt, "for (var i = 0; i < 20; i++) ({i});");
        rt.set_gc_stress(false);
        rt.collect_garbage();
    };
    let outer = rt.new_host_object(class, 1);
    let got: Result<(), ()> = rt.with_pinned([outer, Value::UNDEFINED], |rt| {
        collect(rt);
        assert_eq!(rt.pinned_usage().0, 2);
        // Dentro de otra llamada, que sale antes de tiempo y con un pico grande.
        let inner = rt.new_host_object(class, 2);
        let r: Result<(), ()> = rt.with_pinned(std::iter::repeat_n(inner, 100_000), |rt| {
            collect(rt);
            assert_eq!(rt.pinned_usage().0, 100_002);
            assert!(dead.borrow().is_empty(), "recogidos: {:?}", dead.borrow());
            Err(())
        });
        assert_eq!(r, Err(()));
        // Solo ha soltado lo suyo, y el sitio del pico se devuelve.
        assert_eq!(rt.pinned_usage().0, 2);
        assert!(rt.pinned_usage().1 <= 2048, "sitio: {}", rt.pinned_usage().1);
        collect(rt);
        assert_eq!(*dead.borrow(), [2]);
        Err(())
    });
    assert_eq!(got, Err(()));
    assert_eq!(rt.pinned_usage().0, 0);
    collect(&mut rt);
    assert_eq!(*dead.borrow(), [2, 1]);
}

/// Cadenas largas en `WeakMap` (en uno, de mapa en mapa y con simbolos de clave): se conservan
/// enteras mientras viva la cabeza y se van con ella.
#[test]
fn cadenas_debiles_largas() {
    // En estres cada vuelta de las que montan las cadenas recorre todo lo ya montado: con cadenas
    // cortas, que alli lo que se mira es que ninguna recoleccion corte una.
    let (objects, maps) = if std::env::var_os("SILLAR_JS_ESTRES").is_some() { (5000, 500) } else { (50000, 5000) };
    let mut rt = runtime();
    rt.collect_garbage();
    let empty = rt.memory_usage();
    let build = format!(
        "var w = new WeakMap(), head = {{}}, maps = new WeakMap(), first = {{}}, sym = Symbol(); \
         for (let k = head, i = 0; i < {objects}; i++) {{ const v = {{ i }}; w.set(k, v); k = v }} \
         for (let k = first, m = maps, i = 0; i < {maps}; i++) {{ const next = new WeakMap(), key = {{ i }}; m.set(k, {{ next, key }}); m = next; k = key }} \
         for (let k = sym, i = 0; i < 50; i++) {{ const v = Symbol(i); w.set(k, v); k = v }}"
    );
    rt.eval(&build, "t.js").unwrap();
    rt.collect_garbage();
    let length = "var n = 0; for (let k = head; w.has(k); k = w.get(k)) n++; var p = 0; for (let k = first, m = maps; m.has(k);) { const s = m.get(k); m = s.next; k = s.key; p++ } \
                  var q = 0; for (let k = sym; w.has(k); k = w.get(k)) q++; [n, p, q].join()";
    assert_eq!(ev_in(&mut rt, length), format!("{objects},{maps},50"));
    let full = rt.memory_usage();
    rt.eval("head = first = sym = 0", "t.js").unwrap();
    rt.collect_garbage();
    let after = rt.memory_usage();
    assert!(after < empty + (full - empty) / 16, "{empty} {full} {after}");
}

/// Con el recolector en cada punto seguro, lo que cuelga de una cadena de `WeakMap` sigue en sus
/// colecciones debiles y lo que no, sale de ellas y avisa.
#[test]
fn debiles_tras_cadenas_bajo_estres() {
    let mut rt = runtime();
    rt.set_gc_stress(true);
    rt.eval(
        "var w = new WeakMap(), ws = new WeakSet(), head = {}, gone = [], fr = new FinalizationRegistry(x => gone.push(x)), live, dead; \
         (function () { let k = head; for (let i = 0; i < 40; i++) { const v = { i }; w.set(k, v); k = v } ws.add(k); live = new WeakRef(k); fr.register(k, 'live'); \
         const lost = {}, other = {}; w.set(lost, other); ws.add(other); dead = new WeakRef(other); fr.register(other, 'dead') })()",
        "t.js",
    )
    .unwrap();
    rt.run_microtasks().unwrap();
    for _ in 0..2 {
        rt.collect_garbage();
        rt.run_microtasks().unwrap();
    }
    let check = "let k = head; while (w.has(k)) k = w.get(k); [k.i, ws.has(k), live.deref() === k, dead.deref(), gone.join()].join()";
    assert_eq!(ev_in(&mut rt, check), "39,true,true,,dead");
}
