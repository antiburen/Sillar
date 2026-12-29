//! El motor de expresiones con textos largos, sus atajos sin retroceso y su corte.
#![forbid(unsafe_code)]

use sillar_js::{ErrorKind, Limits, Runtime};
use std::time::{Duration, Instant};

fn ev(rt: &mut Runtime, src: &str) -> String {
    match rt.eval(src, "prueba") {
        Ok(v) => rt.value_to_string(v).unwrap_or_default(),
        Err(e) => format!("{}: {}", e.name, e.message),
    }
}

/// Lo que en un navegador es lineal no se queda sin pasos ni sin pila por largo que sea el texto.
#[test]
fn linear_patterns_work_on_long_strings() {
    let mut rt = Runtime::new(Limits::default());
    for src in [
        r#"/"(?:[^"\\]|\\.)*"/.exec('"' + 'ab\\n'.repeat(750000) + '"')[0].length === 3000002"#,
        r"/^(?:a|b)*c/.test('ab'.repeat(2000000) + 'c')",
        r"/(?:.|\n)*?x/.test('a\n'.repeat(3000000) + 'x')",
        r"/<p>([\s\S]*?)<\/p>/.exec('<p>' + 'var a; '.repeat(600000) + '</p>')[1].length === 4200000",
        r"/[\s\S]*?x/.test('a'.repeat(4000000) + 'x')",
        r"!/\w+@/.test('abcdefgh '.repeat(400000))",
        r"/^(?:ab|c)*$/.test('abc'.repeat(1000000))",
        r"/^(a|b)*c/.exec('ab'.repeat(1000000) + 'c')[1] === 'b'",
        r"/(.|\n)*?x/.exec('a\n'.repeat(1500000) + 'x')[1] === '\n'",
        r#"/"([^"\\]|\\.)*"/.exec('"' + 'ab\\n'.repeat(750000) + '"')[1] === '\\n'"#,
        r"/^(a|bc)*$/.exec('abc'.repeat(1000000))[1] === 'bc'",
    ] {
        assert_eq!(ev(&mut rt, src), "true", "{src}");
    }
}

/// Juntar alternativas en una clase y no guardar retroceso por iteracion no cambia lo que casa:
/// lo mismo con capturas, que impiden los dos atajos.
#[test]
fn the_shortcuts_match_what_backtracking_matches() {
    let mut rt = Runtime::new(Limits::default());
    let src = r#"
        const patterns = ['(?:a|bc)*', '(?:ab)*', '(?:a|b)*b', '"(?:\\\\.|[^"\\\\])*"', '(?:ab|c){2,3}c', '(?:a|bc)*?c', 'c(?:a|b)*c',
            '(?:ab|b)*a', '(?:.|\n)*?c', '(?:a|b){0,3}abc', '^(?:ab|c)*$', '(?<=c)(?:ab|c)*', '(?:ab|a)*b', '(?:a[ab]|b)*ab', '(?:(?:a|b)c|a?c)*b',
            '(?:\\\\a|[ab]c|")*\\\\', '(?=(?:ab|c)*a)(?:abc|b)*', '(?:ab|c)*(?:a|b)*c\\b', '(?:x|y)*', '(?:[^a]a|a)*c'];
        const units = ['a', 'b', 'c', '"', '\\', '\n', ' '];
        let seed = 7;
        const random = n => (seed = (seed * 48271) % 2147483647) % n;
        const shown = m => m && m.index + ':' + m[0];
        const bad = [];
        for (const p of patterns) {
            for (const flags of ['', 'u', 'g']) {
                const fast = new RegExp(p, flags), slow = new RegExp(p.replace(/\(\?:/g, '('), flags);
                for (let i = 0; i < 1500; i++) {
                    let s = '';
                    for (let j = random(14); j > 0; j--) s += units[random(i % 2 ? 3 : units.length)];
                    fast.lastIndex = slow.lastIndex = 0;
                    const a = shown(fast.exec(s)), b = shown(slow.exec(s));
                    if (a !== b) bad.push(p + '/' + flags + ' ' + JSON.stringify(s) + ' ' + a + ' ' + b);
                }
            }
        }
        bad.slice(0, 8).join(' | ') || 'igual'
    "#;
    assert_eq!(ev(&mut rt, src), "igual");
}

/// Repeticiones al azar, con y sin grupo que captura, dentro de otras, con retroceso, miradas y
/// referencias: el atajo da lo mismo que el motor general. A este se le obliga con un `(?=)` en el
/// cuerpo, que no cambia lo que casa.
#[test]
fn repetitions_capture_the_same_as_backtracking() {
    let mut rt = Runtime::new(Limits::default());
    let src = r#"
        let seed = 7;
        const random = n => { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 16) % n; };
        const pick = a => a[random(a.length)];
        const atoms = ['a', 'b', 'c', 'x', '"', '\\\\', '.', '[ab]', '[^a]', '\\n', '\\d', '\u{1F600}'];
        const sequence = () => { let s = pick(atoms); while (!random(3)) s += pick(atoms); return s; };
        const body = () => { const v = [sequence()]; for (let i = random(3); i > 0; i--) v.push(sequence()); return v.join('|'); };
        const quantifier = () => pick(['*', '+', '{2,}', '{1,3}', '{0,2}', '{3}', '{2,5}', '?']) + (random(3) ? '' : '?');
        const units = ['a', 'b', 'c', 'x', '"', '\\', '\n', '1', '\u{1F600}', 'ab', 'bc'];
        const subject = () => { let s = ''; const few = [pick(units), pick(units), pick(units)]; for (let i = random(16); i > 0; i--) s += random(4) ? pick(few) : pick(units); return s; };
        const shown = (re, s, from) => {
            re.lastIndex = from;
            try {
                const m = re.exec(s);
                return JSON.stringify(m && [...m, m.index, m.indices]) + re.lastIndex;
            } catch (e) { return 'sin pasos'; }
        };
        const bad = [];
        let matched = 0, total = 0;
        for (let round = 0; round < 6000; round++) {
            const b = body(), q = quantifier(), capture = random(4) > 0;
            const open = capture ? (random(5) ? '(' : '(?<g>') : '(?:';
            const before = pick(['', '', '^', 'a', '"']), after = pick(['', 'c', '$', 'x', '"', 'a', 'ab', capture ? '\\1' : 'b']);
            const around = pick(['@', '@', '@', '(?:@;?)*', '(?:@c)+?', '(?=@)', '(?!@)a', '(?<=@)', '(@)', '(?:@|b)*']);
            const make = inner => before + around.replace('@', () => inner) + after;
            const fast = make(open + b + ')' + q), slow = make(open + '(?=)(?:' + b + '))' + q);
            const flags = pick(['', 'u', 'v', 'g', 'y', 'd', 'gd', 'uy', 'i', 'du', 's']);
            let one, two;
            try { two = new RegExp(slow, flags); } catch (e) { continue; }
            one = new RegExp(fast, flags);
            for (let i = 0; i < 12; i++) {
                const s = subject(), from = random(3) ? 0 : random(s.length + 1);
                const y = shown(two, s, from);
                // Sin referencia no hay con que comparar; que solo se quede sin pasos el atajo si es fallo.
                if (y === 'sin pasos') continue;
                const x = shown(one, s, from);
                total++;
                if (x[0] === '[') matched++;
                if (x !== y) bad.push('/' + fast + '/' + flags + ' ' + JSON.stringify(s) + ' ' + from + ' ' + x + ' ' + y);
            }
        }
        total > 50000 && matched > 10000 ? bad.slice(0, 8).join(' | ') || 'igual' : 'pocas: ' + matched + '/' + total
    "#;
    assert_eq!(ev(&mut rt, src), "igual");
}

/// Un patron exponencial se queda en los pasos de siempre.
#[test]
fn catastrophic_patterns_still_run_out_of_steps() {
    let mut rt = Runtime::new(Limits::default());
    for src in [r"/^(a+)+$/.test('a'.repeat(40) + 'b')", r"/^(a|aa)*$/.test('a'.repeat(60) + 'b')"] {
        assert_eq!(ev(&mut rt, src), "Error: Regular expression too complex: step limit exceeded", "{src}");
    }
    // Dos alternativas de un caracter son una clase: ya no hay dos caminos que probar.
    assert_eq!(ev(&mut rt, r"/^(a|a)*$/.test('a'.repeat(40) + 'b')"), "false");
}

/// Un runtime con un texto en el que `SEARCH` agota su presupuesto, y lo que tarda sin cortarla.
fn long_search() -> (Runtime, Duration) {
    let mut rt = Runtime::new(Limits::default());
    ev(&mut rt, "globalThis.text = 'a'.repeat(30) + 'b'.repeat(20000000)");
    let start = Instant::now();
    assert_eq!(ev(&mut rt, SEARCH), "sigue");
    let full = start.elapsed();
    (rt, full)
}

const SEARCH: &str = "try { /^(a+)+$/.test(text) } catch (e) {} 'sigue'";

/// La interrupcion (una pagina colgada, `terminate()` de un worker) corta dentro de una busqueda,
/// que con un texto largo tiene muchos pasos por delante. Se mide el tiempo: sin corte dentro del
/// motor el guion tambien acabaria interrumpido, pero al terminar la busqueda.
#[test]
fn a_search_can_be_interrupted() {
    let (mut rt, full) = long_search();
    let handle = rt.interrupt_handle();
    let cut = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        handle.interrupt();
    });
    let start = Instant::now();
    let end = rt.eval(SEARCH, "prueba");
    let took = start.elapsed();
    cut.join().unwrap();
    assert_eq!(end.err().map(|e| e.kind), Some(ErrorKind::Interrupted));
    assert!(took < full / 2, "{took:?} de {full:?}");
}

/// El plazo de un guion corta igual.
#[test]
fn a_search_ends_with_the_time_budget() {
    let (mut rt, full) = long_search();
    rt.set_time_budget(Some(Duration::from_millis(30)));
    let start = Instant::now();
    let end = rt.eval(SEARCH, "prueba");
    let took = start.elapsed();
    assert_eq!(end.err().map(|e| e.kind), Some(ErrorKind::Timeout));
    assert!(took < full / 2, "{took:?} de {full:?}");
}

/// Con `i`, lo mismo que Chrome con los caracteres cuyas equivalencias no salen de pasar a
/// mayusculas o minusculas, en una clase y sueltos; la i sin punto no equivale a ninguna.
#[test]
fn odd_case_equivalences_match_in_classes() {
    let mut rt = Runtime::new(Limits::default());
    for (src, want) in [
        (r"/[\u017Fz]/iu.test('S')", "true"),
        (r"/[\u212A]/iu.test('k')", "true"),
        (r"/[\u00B5]/i.test('\u03BC')", "true"),
        (r"/[\u03C2]/i.test('\u03A3')", "true"),
        (r"/[\u01C5]/iu.test('\u01C6')", "true"),
        (r"/[\u1C80]/iu.test('\u0432')", "true"),
        (r"/[^\u017F]/iu.test('s')", "false"),
        (r"/^\w$/iu.test('\u0131')", "false"),
        (r"/[a-z]/iu.test('\u0131')", "false"),
        (r"/i/iu.test('\u0131')", "false"),
        (r"/\u0131/iu.test('I')", "false"),
        (r"/\u0131/iu.test('\u0131')", "true"),
        (r"/[\u017F]/i.test('s')", "false"),
    ] {
        assert_eq!(ev(&mut rt, src), want, "{src}");
    }
}

#[test]
fn normalization_composes_the_same_every_time() {
    let mut rt = Runtime::new(Limits::default());
    for _ in 0..3 {
        assert_eq!(ev(&mut rt, r"'e\u0301 \ufb01 A\u030a'.normalize('NFKC') === '\u00e9 fi \u00c5'"), "true");
        assert_eq!(ev(&mut rt, r"'\u1100\u1161\u11a8'.normalize() === '\uac01'"), "true");
    }
}

/// Cada posicion de una tirada de `a` se probaba entera: con esto agotaba los pasos de la busqueda.
#[test]
fn una_repeticion_inicial_no_se_reintenta_desde_dentro() {
    let mut rt = Runtime::new(Limits::default());
    assert_eq!(ev(&mut rt, "/a+b/.test('a'.repeat(200000))"), "false");
    assert_eq!(ev(&mut rt, "/\\s+$/.exec(' '.repeat(200000) + 'x  ').index"), "200001");
}

#[test]
fn coincidencias_tras_saltar_una_repeticion() {
    let mut rt = Runtime::new(Limits::default());
    let cases: &[(&str, &str)] = &[
        ("'aaa aab ab b'.match(/a+b/g).join()", "aab,ab"),
        ("JSON.stringify(/(\\w+)@(\\w+)/.exec('uno dos tres@cuatro cinco@x'))", "[\"tres@cuatro\",\"tres\",\"cuatro\"]"),
        ("'xx12px 3em 45px'.match(/\\d+px/g).join()", "12px,45px"),
        // Con referencias atras el principio importa: no se salta nada.
        ("/(\\w+)-\\1/.exec('abc-bc')[0]", "bc-bc"),
        ("/(?<p>a+)b\\k<p>$/.exec('aaaba')[0]", "aba"),
        // Sin minimo, con lo que sigue en la propia clase y con miradas.
        ("'bbxbbbay'.match(/b*y|x*a/g).join()", "a,y"),
        ("/\\w+1/.exec('..ab1c1..')[0]", "ab1c1"),
        ("/\\w+(?<=xy)z/.exec('qq xxyz')[0]", "xxyz"),
        ("/a{2,}(?!a)$/.exec('a aaa')[0]", "aaa"),
        ("/\\d{3,}x/.exec('12x 3456x')[0]", "3456x"),
        ("const r = /[^\\s]+=/g; const s = 'ab cd= e= f'; [r.exec(s)[0], r.lastIndex, r.exec(s)[0], r.exec(s)].join()", "cd=,6,e=,"),
        ("const r = /\\w+!/y; r.lastIndex = 1; String(r.exec(' ab cd!'))", "null"),
        ("/\\u{1F600}+x/u.exec('\\u{1F600}\\u{1F600} \\u{1F600}x')[0].length + /.+x/u.exec('\\u{1F600}\\n\\u{1F600}x').index", "6"),
        ("/[a-z]+:/i.exec('AB cd EF:')[0]", "EF:"),
    ];
    for (src, want) in cases {
        assert_eq!(ev(&mut rt, &format!("{{ {src} }}")), *want, "{src}");
    }
}

fn check(cases: &[(&str, &str)]) {
    let mut rt = Runtime::new(Limits::default());
    for (src, want) in cases {
        assert_eq!(ev(&mut rt, src), *want, "{src}");
    }
}

#[test]
fn emoji_properties_of_strings_match_whole_sequences() {
    check(&[
        // Con la que un editor web decide que es un emoji antes de arrancar.
        (
            r"const r = /^(?:\p{RGI_Emoji}|[\p{Emoji}&&\p{Extended_Pictographic}])$/v;
              ['\u{1F468}\u200D\u{1F469}\u200D\u{1F467}', '\u{1F44D}\u{1F3FD}', '\u{1F1EA}\u{1F1F8}', '\u00A9\uFE0F', 'a', '1'].map(s => +r.test(s)).join('')",
            "111100",
        ),
        (r"'x\u{1F468}\u200D\u{1F4BB}y1\uFE0F\u20E3'.match(/\p{RGI_Emoji}/gv).map(s => s.length).join()", "5,3"),
        (r"/^[\p{RGI_Emoji_Tag_Sequence}]$/v.test('\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}')", "true"),
        (r"/^[\p{RGI_Emoji}--\p{RGI_Emoji_Flag_Sequence}]$/v.test('\u{1F1EA}\u{1F1F8}')", "false"),
        (r"/^[\p{RGI_Emoji}&&\q{\u{1F1EA}\u{1F1F8}|ab}]$/v.test('\u{1F1EA}\u{1F1F8}')", "true"),
        (r"/(?<=^\p{RGI_Emoji})x/v.test('\u{1F468}\u200D\u{1F4BB}x')", "true"),
    ]);
}

/// La mas larga primero, y las demas si lo que sigue no casa; hacia atras y con `i`.
#[test]
fn class_strings_try_the_longest_first_and_backtrack() {
    check(&[
        (r"/[\q{ab|abc|a}]/v.exec('abcd')[0]", "abc"),
        (r"/^[\q{ab|abc}]c$/v.exec('abc')[0]", "abc"),
        (r"/^([\q{a|abc|ab}])(c?)$/v.exec('abc').slice(1).join()", "abc,"),
        (r"/^([x\q{xy|}])y$/v.exec('xy')[1]", "x"),
        (r"/(?<=([\q{abc|bc|c}]))$/v.exec('abc')[1]", "abc"),
        (r"/(?<=^x[\q{abc|bc}])y/v.test('xabcy')", "true"),
        (r"/[\q{aB|C}]/iv.exec('xAb')[0]", "Ab"),
        (r"/(?i:[\q{ab}])c/v.test('ABc') && !/(?i:[\q{ab}])c/v.test('ABC')", "true"),
        (r"/^[\q{}]$/v.test('')", "true"),
        (r"/^[[a-c\q{de|fg}]--\q{de|b}]+$/v.test('afgc') && !/[[a-c\q{de|fg}]--\q{de|b}]/v.test('deb')", "true"),
        (r"/^[\q{ab|cd|e}&&[\q{cd|e|f}f]]+$/v.test('cde') && !/[\q{ab|e}&&\q{f}]/v.test('abef')", "true"),
    ]);
}

/// En `v` con `i` cada conjunto se pliega antes de operar con el.
#[test]
fn v_sets_fold_case_before_set_operations() {
    check(&[
        (r"/[^\q{a}]/iv.test('A')", "false"),
        (r"/[\p{Any}--\q{K}]/iv.test('k')", "false"),
        (r"/\P{ASCII}/iv.test('\u017F')", "false"),
        (r"/[\p{Any}--\p{ASCII}]/iv.test('\u017F')", "false"),
        (r"/[[a-z]--A]/iv.test('a')", "false"),
        (r"/[\p{gc=Lu}&&a]/iv.test('A')", "true"),
        (r"/\P{ASCII}/iv.test('\u00C9')", "true"),
    ]);
}

#[test]
fn class_strings_are_syntax_errors_where_they_cannot_be() {
    let mut rt = Runtime::new(Limits::default());
    for (pattern, flags) in [
        (r"\P{RGI_Emoji}", "v"),
        (r"[\P{Basic_Emoji}]", "v"),
        (r"[^\p{RGI_Emoji}]", "v"),
        (r"[^\q{ab}]", "v"),
        (r"[^[\q{ab}--\q{ab}]]", "v"),
        (r"[[^\q{}]]", "v"),
        (r"\p{RGI_Emoji}", "u"),
        (r"[\p{RGI_Emoji}]", "u"),
        (r"[a-\p{RGI_Emoji}]", "v"),
        (r"[\q{(}]", "v"),
        (r"\q{a}", "v"),
    ] {
        let src = format!("new RegExp({pattern:?}, '{flags}')");
        let e = rt.eval(&src, "prueba").expect_err(&src);
        assert_eq!(e.name, "SyntaxError", "{src}");
    }
    check(&[(r"/[^a--\q{ab}]/v.test('b') && /[^\q{ab}&&a]/v.test('b')", "true")]);
}

/// Un patron hostil no multiplica las tablas sin limite ni retrocede sin fin.
#[test]
fn hostile_class_strings_hit_a_limit() {
    let mut rt = Runtime::new(Limits::default());
    let many = r"new RegExp('\\p{RGI_Emoji}'.repeat(1000), 'v')";
    assert!(ev(&mut rt, many).starts_with("SyntaxError"), "{many}");
    let backtracking = r"/^(?:[\q{aa|aaa}]|[\q{aaaa|aaaaa}])*$/v.test('a'.repeat(200) + 'b')";
    assert!(rt.eval(backtracking, "prueba").is_err(), "{backtracking}");
    check(&[(r"/^[\q{aa|aaa}]+$/v.test('a'.repeat(100000))", "true")]);
}

/// `/re/.test(x)` no crea el objeto mientras `RegExp.prototype` siga como viene: lo que se puede
/// observar es lo mismo que creandolo, tambien con el recolector en cada reserva.
#[test]
fn a_literal_tested_in_place_behaves_like_the_object() {
    let cases = [
        // Lo corriente, con cada tipo de argumento y las banderas que miran `lastIndex`.
        r"var n = 0; for (var w of ['a7', 'b8', 'c7']) if (/7$/.test(w)) n++; n === 2",
        r"[/1/g.test('1'), /1/g.test('1'), /b/y.test('ab'), /a/y.test('ab'), /4/.test(1234), /undefined/.test(void 0)].join() === 'true,true,false,true,true,true'",
        r"/(\d)(x)/.test('5x'); RegExp.$1 === '5' && RegExp.lastMatch === '5x'",
        r"(function () { var s = 'ab'; var f = () => /b/.test(s); return f() })()",
        r"/a/.test(['x', 'a'])",
        // Un `test` puesto por la pagina recibe un objeto nuevo cada vez, con su `lastIndex`.
        r"var t = RegExp.prototype.test, seen = []; RegExp.prototype.test = function (s) { seen.push(this); return t.call(this, s) };
          var r = [0, 1].map(() => /a/g.test('a')).join(); RegExp.prototype.test = t;
          r === 'true,true' && seen.length === 2 && seen[0] !== seen[1] && seen[0].lastIndex === 1 && seen[0].source === 'a'",
        r"var e = RegExp.prototype.exec, self; RegExp.prototype.exec = function (s) { self = this; return null };
          var r = /a/.test('a'); RegExp.prototype.exec = e; r === false && self instanceof RegExp && self.source === 'a'",
        // Los argumentos cambian el prototipo: `test` se leyo antes; `exec`, despues.
        r"var t = RegExp.prototype.test, r = /a/.test((RegExp.prototype.test = () => 'otro', 'a'));
          var u = /a/.test('a'); RegExp.prototype.test = t; r === true && u === 'otro'",
        r"var e = RegExp.prototype.exec, self; var r = /a/.test((RegExp.prototype.exec = function () { self = this; return null }, 'a'));
          RegExp.prototype.exec = e; r === false && self.source === 'a'",
        // Convertir el argumento ejecuta codigo que cambia `exec`.
        r"var e = RegExp.prototype.exec; var r = /a/.test({ toString() { RegExp.prototype.exec = () => null; return 'a' } });
          RegExp.prototype.exec = e; r === false",
        // `test` leido por un accesor, una vez y antes de los argumentos.
        r"var d = Object.getOwnPropertyDescriptor(RegExp.prototype, 'test'), log = [];
          Object.defineProperty(RegExp.prototype, 'test', { configurable: true, get() { log.push('get'); return d.value } });
          var r = /a/.test((log.push('arg'), 'a')); Object.defineProperty(RegExp.prototype, 'test', d); r && log.join() === 'get,arg'",
        r"var t = RegExp.prototype.test; RegExp.prototype.test = 1; var m; try { /a/.test('a') } catch (x) { m = x instanceof TypeError }
          RegExp.prototype.test = t; m === true",
        // Cambiar otra cosa del prototipo (otra forma) deja el camino corriente.
        r"RegExp.prototype.extra = 1; var r = /a/.test('a'); delete RegExp.prototype.extra; r",
        // En un generador, con la llamada a medias.
        r"function* g() { return /a/.test(yield 1) } var it = g(); it.next(); it.next('a').value === true",
    ];
    for stress in [false, true] {
        for src in cases {
            let mut rt = Runtime::new(Limits::default());
            rt.set_gc_stress(stress);
            assert_eq!(ev(&mut rt, src), "true", "{src} (estres {stress})");
        }
    }
}

/// Una busqueda que no acaba da el mismo error, con la misma pila, con el literal que sin el.
#[test]
fn a_literal_test_that_gives_up_fails_like_the_call() {
    let mut rt = Runtime::new(Limits::default());
    let src = r"var s = 'a'.repeat(40) + '!', lines = [];
        try { /^(a+)+\1$/.test(s) } catch (e) { lines.push(e.message, e.stack.split('\n')[1].trim()) }
        lines.join('|')";
    assert_eq!(ev(&mut rt, src), "Regular expression too complex: step limit exceeded|at RegExp.test (<anonymous>)");
}
