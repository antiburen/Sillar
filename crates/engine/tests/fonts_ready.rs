//! `document.fonts.ready` (css-font-loading-3).
#![forbid(unsafe_code)]

mod common;
use common::*;

/// Una monoespaciada del sistema: sus `i` miden mas del doble que las de `serif`.
fn monospace() -> Option<Vec<u8>> {
    let windows = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\cour.ttf";
    [windows.as_str(), "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"]
        .iter()
        .find_map(|p| std::fs::read(p).ok())
}

/// El conjunto no esta listo mientras haya layout por hacer que pueda pedir una fuente: medir al
/// cumplirse `ready` mide ya con ella.
#[test]
fn ready_espera_a_las_fuentes_que_pide_el_layout_pendiente() {
    let mut t = Test::scripted();
    let Some(font) = monospace() else {
        // Por `stderr` directo: asi `cargo x probar` la lista como omitida.
        let _ = std::io::Write::write_all(&mut std::io::stderr(), b"OMITIDA ready_espera_a_las_fuentes: sin monoespaciada\n");
        return;
    };
    t.resource("https://example.test/dir/a.ttf", "font/ttf", font);
    t.load(
        "<style>@font-face{font-family:A;src:url(a.ttf)} span{font:40px A, serif}</style><body><script>\
         window.log = [];\
         const add = () => { const s = document.createElement('span'); s.textContent = 'iiii';\
           document.body.appendChild(s); return s; };\
         const measure = (s, name) => document.fonts.ready.then(() => log.push(name + ' ' + (s.offsetWidth > 70)));\
         addEventListener('load', () => measure(add(), 'load'));\
         </script>",
    );
    t.settle();
    assert_eq!(t.js("log.join()"), "load true");
}
