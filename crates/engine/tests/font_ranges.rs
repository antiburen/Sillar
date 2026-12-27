//! Familias repartidas por `unicode-range` (css-fonts-4 4.5 y 5.2): las caras con la misma
//! anchura, estilo y pesos son una sola fuente. Usan fuentes del sistema.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// Lo que no puede hacer su trabajo lo dice para `cargo x probar`: `println!` lo retiene el arnes
/// y contaria como superado.
fn omitida(motivo: impl std::fmt::Display) {
    let prueba = std::thread::current().name().unwrap_or("?").to_string();
    let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("OMITIDA {prueba}: {motivo}\n").as_bytes());
}

/// Una pagina (con `body`) a la que se sirven Arial (`a.ttf`), Times (`t.ttf`), Courier New
/// (`c.ttf`) y Webdings (`w.ttf`), con la direccion que sea detras de `?`.
fn page(body: &str) -> Option<Test> {
    let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
    let mut t = Test::scripted();
    for (name, file) in [("a", "arial.ttf"), ("t", "times.ttf"), ("c", "cour.ttf"), ("w", "webdings.ttf")] {
        let Ok(data) = std::fs::read(dir.join(file)) else {
            omitida(format_args!("sin {file} en el sistema"));
            return None;
        };
        for n in 0..10 {
            t.resource(&format!("https://example.test/dir/{name}.ttf?{n}"), "font/ttf", &data);
        }
        t.resource(&format!("https://example.test/dir/{name}.ttf"), "font/ttf", data);
    }
    t.load(body);
    for _ in 0..8 {
        t.settle().tick(100);
    }
    Some(t)
}

/// Las caras puras con las que comparar (PA, PT, PC) y `w(familia, texto)`: lo que mide un lienzo.
const PURE: &str = "<style>@font-face{font-family:PA;src:url(a.ttf)}@font-face{font-family:PT;src:url(t.ttf)}\
    @font-face{font-family:PC;src:url(c.ttf)}</style>";
const MEASURE: &str = "const g = document.createElement('canvas').getContext('2d');\
    window.w = (f, s) => { g.font = '200px ' + f; return g.measureText(s).width; };\
    window.same = (a, b, s) => Math.abs(w(a, s) - w(b, s)) < 0.5;\
    ['PA', 'PT', 'PC'].forEach(f => document.fonts.load('20px ' + f));";

fn urls(t: &Test) -> Vec<String> {
    let mut all: Vec<String> = t.urls().iter().filter(|u| u.contains(".ttf?")).map(|u| u.rsplit('/').next().unwrap_or("").to_string()).collect();
    all.sort();
    all
}

#[test]
fn each_character_goes_to_the_last_face_of_the_family_that_has_it() {
    let Some(mut t) = page(&format!(
        "<!DOCTYPE html>{PURE}<style>\
         @font-face{{font-family:R;src:url(a.ttf?1);unicode-range:U+0000-00FF}}\
         @font-face{{font-family:R;src:url(t.ttf?2);unicode-range:U+0100-024F}}\
         @font-face{{font-family:R;src:url(c.ttf?3);unicode-range:U+0400-04FF}}\
         @font-face{{font-family:O;src:url(t.ttf?4);unicode-range:U+0000-024F}}\
         @font-face{{font-family:O;src:url(a.ttf?5);unicode-range:U+0061}}\
         @font-face{{font-family:G;src:url(a.ttf?6);unicode-range:U+0400-04FF}}\
         @font-face{{font-family:G;src:url(w.ttf?7);unicode-range:U+0400-04FF}}\
         @font-face{{font-family:I;src:url(a.ttf?8);unicode-range:U+0000-00FF}}\
         @font-face{{font-family:I;src:url(t.ttf?8);unicode-range:U+0061-007A}}\
         @font-face{{font-family:I;src:url(c.ttf?8);unicode-range:U+0400-04FF, U+0030-0039}}\
         @font-face{{font-family:I;src:url(w.ttf?8);unicode-range:U+0410-044F}}\
         @font-face{{font-family:I;src:url(a.ttf?9);unicode-range:U+0035}}\
         </style><p style='font-family:I'>Ab5 \u{436}</p><p style='font-family:R'>za\u{17c}\u{f3}\u{142}\u{107} g\u{119}</p><p style='font-family:O'>ab</p>\
         <p style='font-family:G'>\u{416}\u{438}</p><script>{MEASURE}</script>"
    )) else {
        return;
    };
    let yes = |t: &mut Test, js: &str| assert_eq!(t.js(js), "true", "{js}");
    // La ł no esta en el rango de la primera, aunque su archivo la tenga.
    yes(&mut t, "same('R', 'PA', 'za') && same('R', 'PT', '\u{142}\u{119}') && !same('PA', 'PT', 'za\u{142}\u{119}')");
    yes(&mut t, "Math.abs(w('R', 'a\u{142}') - w('PA', 'a') - w('PT', '\u{142}')) < 0.5");
    // Con rangos solapados gana la ultima declarada.
    yes(&mut t, "same('O', 'PA', 'a') && same('O', 'PT', 'f')");
    // Si la ultima no tiene el glifo, la anterior.
    yes(&mut t, "same('G', 'PA', '\u{416}\u{438}')");
    // Con muchas caras se buscan por un indice: el orden es el mismo.
    yes(&mut t, "same('I', 'PA', 'A') && same('I', 'PT', 'bz') && same('I', 'PC', '4\u{436}') && same('I', 'PA', '5')");
    yes(&mut t, "Math.abs(w('I', 'Ab5') - w('PA', 'A') - w('PT', 'b') - w('PA', '5')) < 0.5");
    // Solo se piden las que tocan algun caracter usado: en R no hay cirilico.
    assert_eq!(urls(&t), ["a.ttf?1", "a.ttf?5", "a.ttf?6", "a.ttf?8", "a.ttf?9", "c.ttf?8", "t.ttf?2", "t.ttf?4", "t.ttf?8", "w.ttf?7", "w.ttf?8"]);
    // `check` y `load` miran las caras de los caracteres que se les dan.
    assert_eq!(t.js("[document.fonts.check('20px R', 'a\u{142}'), document.fonts.check('20px R', '\u{436}')].join()"), "true,false");
    t.js("document.fonts.load('20px R', '\u{436}').then(f => window.n = f.length)");
    for _ in 0..5 {
        t.settle().tick(100);
    }
    assert_eq!(t.js("[window.n, document.fonts.check('20px R', '\u{436}')].join()"), "1,true");
    assert!(urls(&t).contains(&"c.ttf?3".to_string()));
    yes(&mut t, "same('R', 'PC', '\u{436}')");
}

#[test]
fn the_face_with_the_space_gives_the_metrics_and_a_cluster_is_not_split() {
    let Some(mut t) = page(&format!(
        "<!DOCTYPE html>{PURE}<style>\
         @font-face{{font-family:S;src:url(a.ttf?1);unicode-range:U+0000-00FF}}\
         @font-face{{font-family:S;src:url(a.ttf?2);unicode-range:U+0400-04FF;size-adjust:200%}}\
         @font-face{{font-family:M;src:url(a.ttf?3);unicode-range:U+0020-007F}}\
         @font-face{{font-family:M;src:url(c.ttf?4);unicode-range:U+0300-036F}}\
         div{{font-size:100px;width:10ex}}\
         </style><div id=s style='font-family:S'>a \u{436}</div><div id=p style='font-family:PA'>a</div>\
         <p style='font-family:M'>s\u{326} x</p><script>{MEASURE}</script>"
    )) else {
        return;
    };
    // `ex` sale de la primera cara disponible, la del espacio, aunque otra se declare despues.
    assert_eq!(t.js("document.getElementById('s').offsetWidth === document.getElementById('p').offsetWidth"), "true");
    // La base esta en una cara y la marca en otra: el grafema va entero a la de reserva (la de
    // defecto, Times), no partido entre las dos.
    assert_eq!(t.js("same('M', 'serif', 's\u{326}') && !same('M', 'PA', 's\u{326}')"), "true");
    assert_eq!(t.js("same('M', 'PA', 'x')"), "true");
}

#[test]
fn a_worker_splits_a_family_the_same_way() {
    const SRC: &str = "(async () => {\
        const face = (n, u, range) => { const f = new FontFace(n, `url(${u})`, range ? { unicodeRange: range } : {}); self.fonts.add(f); return f; };\
        face('PA', 'a.ttf'); face('PT', 't.ttf'); face('R', 'a.ttf?1', 'U+0000-00FF'); face('R', 't.ttf?2', 'U+0100-024F'); face('R', 'c.ttf?3', 'U+0400-04FF');\
        await self.fonts.load('20px PA'); await self.fonts.load('20px PT'); const got = await self.fonts.load('20px R', 'a\u{142}');\
        const g = new OffscreenCanvas(10, 10).getContext('2d'), w = (f, s) => { g.font = '200px ' + f; return g.measureText(s).width; };\
        postMessage([got.length, Math.abs(w('R', 'a\u{142}') - w('PA', 'a') - w('PT', '\u{142}')) < 0.5].join()); })().catch(e => postMessage(String(e)));";
    let Some(mut t) = page("<!DOCTYPE html>") else { return };
    t.resource("https://example.test/dir/w.js", "text/javascript; charset=utf-8", SRC);
    t.js("new Worker('w.js').onmessage = e => { document.title = e.data; }");
    for _ in 0..200 {
        t.settle().tick(20);
        if !t.js("document.title").is_empty() {
            break;
        }
        std::thread::yield_now();
    }
    assert_eq!(t.js("document.title"), "2,true");
    assert_eq!(urls(&t), ["a.ttf?1", "t.ttf?2"]);
}

#[test]
fn files_that_arrive_together_are_adopted_together() {
    let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
    let Ok(data) = std::fs::read(dir.join("arial.ttf")) else { return omitida("sin arial.ttf en el sistema") };
    let url = |n: &str| format!("https://example.test/dir/{n}.ttf");
    let mut t = Test::scripted();
    t.resource(&url("a"), "font/ttf", &data);
    t.host.stalled = vec![url("b"), url("c")];
    t.load_pending(
        "<!DOCTYPE html><style>@font-face{font-family:A;src:url(a.ttf)}@font-face{font-family:B;src:url(b.ttf)}\
         @font-face{font-family:C;src:url(c.ttf)}</style><p style='font-family:A'>a</p><p style='font-family:B'>b</p><p style='font-family:C'>c</p>",
    );
    let status = |t: &mut Test| t.js("[...document.fonts].map(f => f.status).join()");
    // Deja pasar vueltas sin mover el reloj de la pagina; la fuente se abre en otro hilo.
    let turns = |t: &mut Test, until: &str| {
        for _ in 0..2000 {
            t.tick(0);
            t.paint();
            if status(t) == until {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        status(t)
    };
    let arrive = |t: &mut Test, n: &str| {
        let id = t.host.requests.iter().find(|r| r.1.url == url(n)).expect("sin pedir").0;
        t.page.fetch_response(&mut t.host, id, &head(&url(n), "font/ttf"));
        t.page.fetch_data(&mut t.host, id, &data);
        t.page.fetch_end(&mut t.host, id, true);
    };
    assert_eq!(turns(&mut t, "loaded,loading,loading"), "loaded,loading,loading");
    // `b` llega enseguida y `c` sigue bajando: se la espera un poco.
    arrive(&mut t, "b");
    assert_eq!(turns(&mut t, "loaded,loaded,loading"), "loaded,loading,loading");
    t.tick(100);
    assert_eq!(turns(&mut t, "loaded,loaded,loading"), "loaded,loaded,loading");
    // La ultima no tiene a quien esperar.
    arrive(&mut t, "c");
    assert_eq!(turns(&mut t, "loaded,loaded,loaded"), "loaded,loaded,loaded");
}

/// Una cara del documento se pide aunque solo la use el texto de un arbol de sombra: la busqueda
/// recorre el arbol aplanado, y lo que no llega a pintarse sigue sin pedir nada.
#[test]
fn text_in_a_shadow_tree_asks_for_the_fonts_of_the_document() {
    let mut face = String::new();
    for (n, family) in ["In", "Slotted", "Nested", "Before", "Fallback", "Unslotted"].into_iter().enumerate() {
        face.push_str(&format!("@font-face{{font-family:{family};src:url(a.ttf?{n})}}"));
    }
    let Some(t) = page(&format!(
        "<!DOCTYPE html><style>{face}</style><div id=h><span style='font-family:Slotted'>s</span></div><div id=u><span style='font-family:Unslotted'>u</span></div>\
         <script>h.attachShadow({{mode:'open'}}).innerHTML = '<style>.i {{ font-family: In }} .b::before {{ content: \"b\"; font-family: Before }}</style>\
         <p class=i>i</p><p class=b></p><slot></slot><slot name=none><p style=\"font-family:Fallback\">f</p></slot><div id=deep></div>';\
         h.shadowRoot.getElementById('deep').attachShadow({{mode:'open'}}).innerHTML = '<p style=\"font-family:Nested\">n</p>';\
         u.attachShadow({{mode:'open'}});</script>"
    )) else {
        return;
    };
    assert_eq!(urls(&t), ["a.ttf?0", "a.ttf?1", "a.ttf?2", "a.ttf?3", "a.ttf?4"]);
}
