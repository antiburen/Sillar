//! `Intl` contrastado con un navegador de referencia: `intl/chrome.txt` guarda, para cada
//! expresion de `intl/cases.js`, el resultado de Chrome. Las diferencias conocidas estan en
//! `intl/diferencias.txt` y la prueba comprueba que la lista siga al dia.
#![forbid(unsafe_code)]

use sillar_js::{Limits, Runtime};
use std::collections::HashSet;

fn runtime() -> Runtime {
    let mut rt = Runtime::new(Limits::default());
    rt.eval(include_str!("intl/cases.js"), "cases.js").unwrap();
    rt
}

fn run(rt: &mut Runtime, expr: &str) -> String {
    let code = format!("JSON.stringify((0, eval)({}))", serde(expr));
    match rt.eval(&code, "caso") {
        Ok(v) => rt.value_to_string(v).unwrap_or_default(),
        Err(e) => format!("ERROR {}", e.name),
    }
}

/// Literal de cadena JS.
fn serde(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            c if (c as u32) < 0x20 || (c as u32) > 0xFFFF => {
                let mut b = [0; 2];
                for u in c.encode_utf16(&mut b) {
                    o.push_str(&format!("\\u{u:04x}"));
                }
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

#[test]
fn matches_the_reference_browser() {
    let mut rt = runtime();
    let known: HashSet<&str> = include_str!("intl/diferencias.txt").lines().filter(|l| !l.starts_with('#') && !l.is_empty()).collect();
    let report = std::env::var_os("SILLAR_INTL_INFORME").is_some();
    let (mut bad, mut stale, mut total) = (Vec::new(), Vec::new(), 0);
    for line in include_str!("intl/chrome.txt").lines() {
        let Some((expr, want)) = line.split_once('\t') else { continue };
        total += 1;
        let got = run(&mut rt, expr);
        if got == want {
            if known.contains(expr) {
                stale.push(expr);
            }
        } else if !known.contains(expr) {
            if report {
                println!("{expr}\n  nuestro: {got}\n  chrome:  {want}");
            }
            bad.push(expr);
        }
    }
    let n = rt.eval("CASES.length", "n").unwrap().as_number().unwrap() as usize;
    assert_eq!(n, total, "chrome.txt no corresponde a cases.js");
    assert!(bad.is_empty(), "{} de {total} casos difieren del navegador de referencia; el primero: {}", bad.len(), bad[0]);
    assert!(stale.is_empty(), "{} casos de diferencias.txt ya coinciden; el primero: {}", stale.len(), stale[0]);
}

fn ev(rt: &mut Runtime, src: &str) -> String {
    match rt.eval(src, "prueba") {
        Ok(v) => rt.value_to_string(v).unwrap_or_default(),
        Err(e) => format!("{}: {}", e.name, e.message),
    }
}

/// Cambios de hora de la regla europea alrededor de 2026, con `std` minutos de base.
fn europe(std: i32) -> Vec<(i64, i32)> {
    vec![
        (0, std),
        (1_743_296_400_000, std + 60),
        (1_761_440_400_000, std),
        (1_774_746_000_000, std + 60),
        (1_792_890_000_000, std),
        (1_806_195_600_000, std + 60),
        (1_824_944_400_000, std),
    ]
}

/// El nombre de zona sale de la tabla de `Date` y no dice mas que ella.
#[test]
fn local_zone_matches_date() {
    let mut rt = Runtime::new(Limits::default());
    let zone = "new Intl.DateTimeFormat().resolvedOptions().timeZone";
    assert_eq!(ev(&mut rt, zone), "UTC");
    rt.set_timezone(&europe(60));
    assert_eq!(ev(&mut rt, zone), "Europe/Madrid");
    // Verano e invierno coinciden con los campos locales de `Date`, y con la zona por su nombre.
    let same = "[0, 5].every(m => { const d = new Date(Date.UTC(2026, m, 15, 12)); const h = z => +new Intl.DateTimeFormat('es', { hour: 'numeric', timeZone: z }).format(d); return h() === d.getHours() && h('Europe/Paris') === d.getHours() && h('UTC') === 12 })";
    assert_eq!(ev(&mut rt, same), "true");
    rt.set_timezone(&[]);
    rt.set_timezone_offset(-180);
    assert_eq!(ev(&mut rt, zone), "America/Sao_Paulo");
    rt.set_timezone_offset(345);
    assert_eq!(ev(&mut rt, zone), "+05:45");
    rt.set_timezone(&[(0, 60), (1_770_000_000_000, 90), (1_780_000_000_000, 60)]);
    assert_eq!(ev(&mut rt, zone), "Etc/Unknown");
    assert_eq!(
        ev(&mut rt, "new Date(1775000000000).toLocaleTimeString('es') === new Date(1775000000000).toTimeString().slice(0, 8).replace(/^0/, '')"),
        "true"
    );
}

/// Con el nombre que da el anfitrion se anuncia ese, tambien en el hemisferio sur, del que la
/// tabla sola no dice cual es.
#[test]
fn named_zone_is_announced() {
    let mut rt = Runtime::new(Limits::default());
    rt.set_default_locale("es-ES");
    let zone = "new Intl.DateTimeFormat().resolvedOptions().timeZone";
    let long = "new Date(Date.UTC(2026, 6, 15, 12)).toString().split('(')[1]";
    rt.set_timezone(&europe(60));
    rt.set_timezone_name("Europe/Paris");
    assert_eq!(ev(&mut rt, zone), "Europe/Paris");
    let sydney = [(0, 600), (1759593600000, 660), (1775318400000, 600), (1791043200000, 660), (1806768000000, 600)];
    rt.set_timezone(&sydney);
    rt.set_timezone_name("Australia/Sydney");
    assert_eq!(ev(&mut rt, zone), "Australia/Sydney");
    assert_eq!(ev(&mut rt, "new Intl.DateTimeFormat('es', { timeZone: 'australia/sydney', hour: 'numeric' }).format(Date.UTC(2026, 6, 15, 2))"), "12");
    assert_eq!(ev(&mut rt, long), "hora estándar de Australia oriental)");
    rt.set_timezone_name("Etc/UTC");
    assert_eq!(ev(&mut rt, zone), "UTC");
    // Lo que no parece un nombre no se anuncia.
    rt.set_timezone_name("a b");
    assert_eq!(ev(&mut rt, zone), "Etc/Unknown");
}

/// Con la tabla en segundos y su marca de final: las horas solares de antes de 1900 no son
/// minutos enteros, y despues de lo calculado cada ano sigue las reglas de uno igual.
#[test]
fn zone_history_and_its_rules_past_the_end() {
    let mut rt = Runtime::new(Limits::default());
    rt.set_default_locale("es-ES");
    // Solar hasta 1901; regla europea de 2070 a 2100, calculada hasta 2101.
    let changes = ev(
        &mut rt,
        "const last = (y, m) => { const d = new Date(Date.UTC(y, m + 1, 0, 1)); return d.getTime() - d.getUTCDay() * 864e5 }; \
         const out = []; for (let y = 2070; y <= 2100; y++) out.push(last(y, 2), 7200, last(y, 9), 3600); out.join()",
    );
    let mut table = vec![(-5_364_662_400_000, -884), (-2_177_452_800_000, 3_600)];
    let numbers: Vec<i64> = changes.split(',').map(|n| n.parse().unwrap()).collect();
    table.extend(numbers.chunks(2).map(|c| (c[0], c[1] as i32)));
    table.push((4_133_980_800_000, 3_600));
    rt.set_timezone_seconds(&table);
    for (src, want) in [
        ("new Date(1890, 0, 1).getTimezoneOffset()", "14.733333333333333"),
        ("new Date(1890, 0, 1).getTime()", "-2524520716000"),
        ("new Date(1890, 0, 1).toTimeString().slice(0, 17)", "00:00:00 GMT-0014"),
        ("new Intl.DateTimeFormat('en', { timeZoneName: 'longOffset' }).format(Date.UTC(1890, 0, 15)).split(', ')[1]", "GMT-00:14:44"),
        // Los anos 2101 (empieza en sabado), 2200 y 2400 no estan en la tabla. 2112 es bisiesto y
        // empieza en viernes: entre 2073 y 2100 no hay ninguno asi, porque 2100 no lo es.
        ("[2101, 2200, 2400].map(y => [0, 6].map(m => new Date(Date.UTC(y, m, 15)).getTimezoneOffset())).join()", "-60,-120,-60,-120,-60,-120"),
        ("new Date(Date.UTC(2112, 8, 1, 22)).getTimezoneOffset()", "-120"),
        // El cambio de 2101: 27 de marzo a la 01:00 UTC.
        ("[0, 1].map(s => new Date(Date.UTC(2101, 2, 27, 1) - 1000 + s * 1000).getTimezoneOffset()).join()", "-60,-120"),
    ] {
        assert_eq!(ev(&mut rt, src), want, "{src}");
    }
    // Sin la marca, despues del ultimo cambio rige su desplazamiento.
    table.pop();
    rt.set_timezone_seconds(&table);
    assert_eq!(ev(&mut rt, "new Date(Date.UTC(2200, 6, 15)).getTimezoneOffset()"), "-60");
}

/// Lo que no se incluye se declara: idiomas sin datos, zonas desconocidas, otros calendarios.
#[test]
fn unsupported_data_is_declared() {
    let mut rt = Runtime::new(Limits::default());
    for (src, want) in [
        ("Intl.NumberFormat.supportedLocalesOf(['ja', 'es-AR', 'zh-TW', 'eu-ES', 'tlh']).join()", "es-AR,eu-ES"),
        ("new Intl.DateTimeFormat('ja').resolvedOptions().locale", "en-US"),
        ("new Intl.DateTimeFormat('es-AR').resolvedOptions().locale", "es-AR"),
        ("new Intl.Collator('es-ES').resolvedOptions().locale", "es"),
        ("new Intl.Collator('es-ES-u-kn').resolvedOptions().locale", "es-u-kn"),
        ("new Intl.Collator('en-US').resolvedOptions().locale", "en-US"),
        ("new Intl.PluralRules('es-AR').resolvedOptions().locale", "es"),
        ("new Intl.PluralRules('pt-PT').resolvedOptions().locale", "pt-PT"),
        ("new Intl.NumberFormat('es-AR').resolvedOptions().locale", "es-AR"),
        ("new Intl.DateTimeFormat('es', { timeZone: 'Asia/Kathmandu' })", "RangeError: Invalid time zone specified: Asia/Kathmandu"),
        ("new Intl.DateTimeFormat('es', { calendar: 'hebrew' }).resolvedOptions().calendar", "gregory"),
        ("new Intl.NumberFormat('es-u-nu-arab').resolvedOptions().numberingSystem", "latn"),
        ("typeof Intl.v8BreakIterator", "undefined"),
        ("new Intl.NumberFormat('gl', { style: 'currency', currency: 'EUR' }).format(12345.6)", "12.345,60\u{a0}\u{20ac}"),
        ("new Intl.DateTimeFormat('eu', { dateStyle: 'long', timeZone: 'UTC' }).format(0)", "1970(e)ko urtarrilaren 1(a)"),
    ] {
        assert_eq!(ev(&mut rt, src), want, "{src}");
    }
}

/// Entradas hostiles: ni panicos ni memoria sin limite.
#[test]
fn hostile_input() {
    let mut rt = Runtime::new(Limits { heap_bytes: 64 << 20, ..Limits::default() });
    rt.set_time_budget(Some(std::time::Duration::from_secs(5)));
    for src in [
        "new Intl.NumberFormat('es', { maximumFractionDigits: 100 }).format(5e-324).length > 0",
        "new Intl.NumberFormat('en').format('9'.repeat(1e6)).length > 0",
        "new Intl.NumberFormat('en').format('1e999999999999').length > 0",
        "new Intl.NumberFormat('en', { notation: 'compact' }).format(1e300).length > 0",
        "new Intl.DateTimeFormat('es', { dateStyle: 'full', era: undefined }).format(-8.64e15).length > 0",
        "new Intl.DateTimeFormat('es', { timeZone: '-23:59' }).formatRange(-8.64e15, 8.64e15).length > 0",
        "try { new Intl.Locale('a'.repeat(1e6)) } catch (e) { e.name === 'RangeError' }",
        "try { Intl.getCanonicalLocales('en-' + 'x-'.repeat(1e5)) } catch (e) { e.name === 'RangeError' }",
        "Array.from(new Intl.Segmenter('es', { granularity: 'word' }).segment('\\ud800\\udfff\\udc00 a\\ud83d')).length > 0",
        "new Intl.Collator('es').compare('\\ud800', '\\udc00') !== 0",
        "new Intl.DisplayNames('es', { type: 'language' }).of('en-US-u'.slice(0, 5)) !== ''",
    ] {
        assert_eq!(ev(&mut rt, src), "true", "{src}");
    }
}

/// Los objetos de `Intl` sobreviven al recolector en modo estricto.
#[test]
fn survives_gc_stress() {
    let mut rt = Runtime::new(Limits::default());
    rt.set_gc_stress(true);
    let src = "const f = new Intl.NumberFormat('es').format, c = new Intl.Collator('es').compare; \
               const s = []; for (const x of new Intl.Segmenter('es', { granularity: 'word' }).segment('uno dos')) s.push(x.segment); \
               [f(12345.5), ['ñ', 'o', 'n'].sort(c).join(''), s.join('|'), new Intl.ListFormat('es').format(new Set(['a', 'b'])), JSON.stringify(new Intl.DateTimeFormat('es', { timeZone: 'UTC' }).formatToParts(0)).length].join(';')";
    assert_eq!(ev(&mut rt, src), "12.345,5;nño;uno| |dos;a y b;150");
}

/// `Date.prototype.toString` y `toTimeString` terminan, como en Chrome, con el nombre largo de la
/// zona local en el idioma por defecto; `toDateString` no lo lleva.
#[test]
fn date_to_string_names_local_zone() {
    let mut rt = Runtime::new(Limits::default());
    assert_eq!(ev(&mut rt, "new Date(0).toString()"), "Thu Jan 01 1970 00:00:00 GMT+0000 (Coordinated Universal Time)");
    rt.set_timezone(&europe(60));
    rt.set_default_locale("es-ES");
    let winter = "new Date(Date.UTC(2026, 0, 15, 12)).toString()";
    assert_eq!(ev(&mut rt, winter), "Thu Jan 15 2026 13:00:00 GMT+0100 (hora estándar de Europa central)");
    assert_eq!(ev(&mut rt, "new Date(Date.UTC(2026, 6, 15, 12)).toTimeString()"), "14:00:00 GMT+0200 (hora de verano de Europa central)");
    assert_eq!(ev(&mut rt, "new Date(Date.UTC(2026, 6, 15, 12)).toDateString()"), "Wed Jul 15 2026");
    rt.set_default_locale("en-US");
    assert_eq!(ev(&mut rt, winter), "Thu Jan 15 2026 13:00:00 GMT+0100 (Central European Standard Time)");
    assert!(ev(&mut rt, "Date()").ends_with(')'));
    // Sin nombre en los datos: el desplazamiento.
    rt.set_timezone(&[]);
    rt.set_timezone_offset(345);
    assert_eq!(ev(&mut rt, "new Date(0).toTimeString()"), "05:45:00 GMT+0545 (GMT+05:45)");
    assert_eq!(ev(&mut rt, "new Date(NaN).toString()"), "Invalid Date");
}

/// `localeCompare` y los `toLocale*` guardan el formateador: lo que la pagina puede ver, igual.
#[test]
fn cached_formatters_follow_the_page_and_the_host() {
    let mut rt = Runtime::new(Limits::default());
    rt.set_default_locale("es-ES");
    for (src, want) in [
        // La segunda vez es la guardada; otras opciones u otro idioma, otro formateador.
        (
            "const n = 12345.5; [n.toLocaleString(), n.toLocaleString(), n.toLocaleString('en'), n.toLocaleString()].join(';')",
            "12.345,5;12.345,5;12,345.5;12.345,5",
        ),
        (
            "const o = { minimumFractionDigits: 2 }; const a = n.toLocaleString('es', o); o.minimumFractionDigits = 3; [a, n.toLocaleString('es', o), n.toLocaleString('es')].join(';')",
            "12.345,50;12.345,500;12.345,5",
        ),
        // Los getters se leen en cada llamada.
        ("let reads = 0; const g = { get style() { reads++; return 'percent' } }; n.toLocaleString('es', g); n.toLocaleString('es', g); reads", "2"),
        ("const p = new Proxy({}, { get(t, k) { reads++ } }); n.toLocaleString('es', p); const r = reads; n.toLocaleString('es', p); reads > r", "true"),
        // Heredadas, y no enumerables: tambien cuentan.
        ("const h = Object.create({ style: 'percent' }); [(0.5).toLocaleString('es', {}), (0.5).toLocaleString('es', h)].join(';')", "0,5;50\u{a0}%"),
        ("const i = Object.defineProperty({}, 'style', { value: 'percent' }); (0.5).toLocaleString('es', i)", "50\u{a0}%"),
        (
            "Object.prototype.style = 'percent'; const q = (0.5).toLocaleString('es', {}); delete Object.prototype.style; q + (0.5).toLocaleString('es', {})",
            "50\u{a0}%0,5",
        ),
        // Demasiadas propiedades o un texto enorme: no se hace clave, y todo sigue igual.
        (
            "const big = { style: 'percent' }; for (let i = 0; i < 100; i++) big['k' + i] = i; (0.5).toLocaleString('es', big) + (0.5).toLocaleString('es', big)",
            "50\u{a0}%50\u{a0}%",
        ),
        ("const long = { style: 'percent', x: 'a'.repeat(1e6) }; (0.5).toLocaleString('es', long) + (0.5).toLocaleString('es', long)", "50\u{a0}%50\u{a0}%"),
        // Una lista de idiomas: se lee en cada llamada, y lo que no es suyo (un hueco, un getter) tambien.
        (
            "const l = ['es']; const b = n.toLocaleString(l); l[0] = 'en'; [b, n.toLocaleString(l), n.toLocaleString([]), n.toLocaleString(['es', 'en'])].join(';')",
            "12.345,5;12,345.5;12.345,5;12.345,5",
        ),
        (
            "Array.prototype[0] = 'en'; const c = n.toLocaleString([, 'es']); delete Array.prototype[0]; c + ';' + n.toLocaleString([, 'es'])",
            "12,345.5;12.345,5",
        ),
        ("let got = 0; const w = Object.defineProperty([], 0, { get() { got++; return 'es' } }); n.toLocaleString(w); n.toLocaleString(w); got", "2"),
        ("[[1], [1]].map(x => { try { n.toLocaleString(x) } catch (e) { return e.name } }).join()", "TypeError,TypeError"),
        // Un error no se guarda.
        ("[1, 2].map(() => { try { n.toLocaleString('es', { style: 'x' }) } catch (e) { return e.name } }).join()", "RangeError,RangeError"),
        ("new Date(0).toLocaleDateString() + new Date(0).toLocaleTimeString() + new Date(0).toLocaleDateString()", "1/1/19700:00:001/1/1970"),
        ("123456789n.toLocaleString() + ['b', 'a', 'ñ', 'n', 'o'].sort((a, b) => a.localeCompare(b)).join('')", "123.456.789abnño"),
    ] {
        assert_eq!(ev(&mut rt, src), want, "{src}");
    }
    // El anfitrion cambia la zona o el idioma: se rehace, tambien lo creado sin `timeZone`.
    rt.set_timezone_offset(60);
    assert_eq!(ev(&mut rt, "new Date(0).toLocaleTimeString()"), "1:00:00");
    rt.set_default_locale("en-US");
    assert_eq!(ev(&mut rt, "new Date(0).toLocaleTimeString() + ';' + n.toLocaleString()"), "1:00:00 AM;12,345.5");
    // Como lo hace la ventana: la tabla de cambios y el nombre.
    rt.set_timezone_seconds(&[(0, -5 * 3600)]);
    rt.set_timezone_name("America/New_York");
    let now = "new Date(0).toLocaleString() + ';' + Intl.DateTimeFormat().resolvedOptions().timeZone";
    assert_eq!(ev(&mut rt, now), "12/31/1969, 7:00:00 PM;America/New_York");
    rt.set_timezone_seconds(&[(0, 9 * 3600)]);
    rt.set_timezone_name("Asia/Tokyo");
    assert_eq!(ev(&mut rt, now), "1/1/1970, 9:00:00 AM;Asia/Tokyo");
}

/// El atajo de la colacion (la primera diferencia primaria) da lo mismo que el camino completo,
/// que es el que toma un texto que empieza por una letra de fuera del latin.
#[test]
fn collation_shortcut_matches_the_full_comparison() {
    let mut rt = Runtime::new(Limits::default());
    let src = "let s = 9; const rnd = n => (s = (Math.imul(s, 1103515245) + 12345) >>> 0) % n;
        const letters = 'aAbBcnNñÑzáÁàéÉüçøØßæđłŁ -_.,:$&\\u0001\\u00A0\\u00AD012349½ǅǈɐ';
        const word = () => Array.from({ length: rnd(5) }, () => letters[rnd(letters.length)]).join('');
        const bad = [];
        for (const loc of ['es', 'en']) for (const o of [{}, { sensitivity: 'base' }, { sensitivity: 'accent' }, { sensitivity: 'case' }, { numeric: true }, { caseFirst: 'upper' }, { ignorePunctuation: true }]) {
            const c = new Intl.Collator(loc, o);
            for (let i = 0; i < 1500; i++) {
                const a = word(), b = rnd(3) ? word() : a.slice(0, rnd(a.length + 1)) + word();
                if (c.compare(a, b) !== c.compare('α' + a, 'α' + b)) bad.push([loc, JSON.stringify(o), a, b]);
            }
        }
        bad.slice(0, 5).join(';') + bad.length";
    assert_eq!(ev(&mut rt, src), "0");
}

/// La `ñ` pesa como letra propia se escriba como se escriba, tambien con otras marcas entre la `n` y la tilde
/// (como hace Chrome).
#[test]
fn spanish_enye_however_written() {
    let mut rt = Runtime::new(Limits::default());
    let src = "const c = (a, b, o) => a.localeCompare(b, 'es', o); [c('\\u00f1\\u0323', 'n\\u0323\\u0303'), c('\\u00f1\\u0323', 'nz'), \
        c('n\\u0303\\u0323', 'nz'), c('n\\u0300\\u0303', 'nz'), c('n\\u0303', '\\u00f1'), c('\\u00f1\\u0300\\u0308', 'NA'), \
        c('n\\u0345\\u0303', 'nz'), c('n\\u0307\\u0303', 'nz'), c('n\\u0303\\u0300', 'nz'), c('\\u01f9', 'nz'), c('n\\u0328\\u0303', 'nz'), \
        c('\\u0144\\u0303', 'nz'), c('n\\u00ad\\u0303', 'nz'), c('n\\u034f\\u0303', 'nz'), c('\\u0146\\u0303', 'nz'), \
        c('\\u00f1', 'nz', { sensitivity: 'base' }), c('n\\u0303', 'n', { sensitivity: 'base' })].join()";
    assert_eq!(ev(&mut rt, src), "0,1,1,-1,0,1,1,-1,1,-1,1,-1,-1,-1,1,1,1");
}

/// `format` escribe los decimales corrientes de una vez; `formatToParts`, por partes: lo mismo.
#[test]
fn format_and_its_parts_spell_the_same() {
    let mut rt = Runtime::new(Limits::default());
    let src = "const values = [0, -0, 1, -1, 12, 999, 1000, 1234, 12345, 123456, 1234567.891, -1234567.891, 1e21, 123456789012345680000, 1e-7, 0.0004, -0.0004, 99.9995, 999999.9995, Infinity, -Infinity, NaN, 5e-324, 1.7976931348623157e308]; \
        const options = [undefined, { useGrouping: false }, { useGrouping: 'min2' }, { useGrouping: 'always' }, { signDisplay: 'always' }, { signDisplay: 'exceptZero' }, { signDisplay: 'negative' }, { signDisplay: 'never' }, { minimumFractionDigits: 2 }, { maximumSignificantDigits: 3 }, { minimumIntegerDigits: 6 }]; \
        let bad = ''; for (const l of ['en', 'es', 'es-ES', 'es-MX', 'de', 'fr', 'it', 'pt', 'pt-PT', 'ca', 'gl', 'eu', 'en-GB', 'en-IN', 'de-CH']) for (const o of options) { const f = new Intl.NumberFormat(l, o); \
        for (const v of values) { const a = f.format(v), b = f.formatToParts(v).map(p => p.value).join(''); if (a !== b) bad += l + ' ' + JSON.stringify(o) + ' ' + v + ': ' + a + ' / ' + b + ';' } } bad";
    assert_eq!(ev(&mut rt, src), "");
}
