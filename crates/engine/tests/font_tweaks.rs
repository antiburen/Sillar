//! Los descriptores de `@font-face` que cambian las medidas de una cara (css-fonts-4 y 5):
//! `size-adjust`, `ascent-override`, `descent-override`, `line-gap-override`,
//! `font-feature-settings` y `font-variation-settings`. Usan fuentes del sistema.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// Lo que no puede hacer su trabajo lo dice para `cargo x probar`: `println!` lo retiene el arnes
/// y contaria como superado.
fn omitida(motivo: impl std::fmt::Display) {
    let prueba = std::thread::current().name().unwrap_or("?").to_string();
    let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("OMITIDA {prueba}: {motivo}\n").as_bytes());
}

/// Una pagina con `arial.ttf` servida como `a.ttf` y `bahnschrift.ttf` (variable) como `v.ttf`.
fn page(body: &str) -> Option<Test> {
    let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
    let (Ok(arial), Ok(variable)) = (std::fs::read(dir.join("arial.ttf")), std::fs::read(dir.join("bahnschrift.ttf"))) else {
        omitida("sin Arial o Bahnschrift en el sistema");
        return None;
    };
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/a.ttf", "font/ttf", arial).resource("https://example.test/dir/v.ttf", "font/ttf", variable);
    t.load(body);
    for _ in 0..5 {
        t.settle().tick(100);
    }
    Some(t)
}

/// Ancho y alto de la caja de cada elemento, redondeados.
const BOX: &str = "window.w = id => Math.round(document.getElementById(id).getBoundingClientRect().width);\
    window.h = id => Math.round(document.getElementById(id).getBoundingClientRect().height);";

#[test]
fn size_adjust_and_the_metric_overrides_change_the_layout() {
    let Some(mut t) = page(&format!(
        "<!DOCTYPE html><style>\
         @font-face{{font-family:A;src:url(a.ttf)}}\
         @font-face{{font-family:B;src:url(a.ttf);size-adjust:200%}}\
         @font-face{{font-family:C;src:url(a.ttf);ascent-override:100%;descent-override:50%;line-gap-override:25%}}\
         @font-face{{font-family:L;src:local(Arial);size-adjust:50%}}\
         body{{font-size:20px}} span,.ex{{display:inline-block;white-space:nowrap}} .ex{{width:10ex}} .ch{{width:10ch}}\
         </style>\
         <span id=a style='font-family:A'>MMMMMMMM</span><br><span id=b style='font-family:B'>MMMMMMMM</span><br>\
         <span id=l style='font-family:L'>MMMMMMMM</span><br>\
         <div class=ex id=xa style='font-family:A'></div><div class=ex id=xb style='font-family:B'></div>\
         <div class=ex id=ha style='font-family:A;width:10ch'></div><div class=ex id=hb style='font-family:B;width:10ch'></div>\
         <div id=c style='font-family:C'>x</div><span id=cs style='font-family:C;display:inline'>x</span><script>{BOX}</script>"
    )) else {
        return;
    };
    let near = |t: &mut Test, js: &str| assert_eq!(t.js(js), "true", "{js}");
    near(&mut t, "Math.abs(w('b') - 2 * w('a')) <= 1 && Math.abs(2 * w('l') - w('a')) <= 1");
    near(&mut t, "Math.abs(w('xb') - 2 * w('xa')) <= 1 && Math.abs(w('hb') - 2 * w('ha')) <= 1");
    // El tamano calculado no cambia: solo el de las letras de esa cara.
    assert_eq!(t.js("getComputedStyle(document.getElementById('b')).fontSize"), "20px");
    // `line-height: normal` son 20 + 10 + 5; la caja en linea, el ascenso y el descenso.
    assert_eq!(t.js("[h('c'), h('cs')].join()"), "35,30");
    // Los lienzos miden igual.
    near(
        &mut t,
        "const g = document.createElement('canvas').getContext('2d'), m = f => { g.font = '20px ' + f; return g.measureText('MMMMMMMM'); };\
         Math.abs(m('B').width - 2 * m('A').width) < 0.5 && Math.round(m('C').fontBoundingBoxAscent) === 20 && Math.round(m('C').fontBoundingBoxDescent) === 10",
    );
}

#[test]
fn the_descriptors_of_a_font_face_object_are_read_applied_and_checked() {
    let Some(mut t) = page(&format!(
        "<!DOCTYPE html><style id=s>@font-face{{font-family:S;src:url(a.ttf);ascent-override:90%;size-adjust:110%}}\
         span{{font:20px D, A;white-space:nowrap}} @font-face{{font-family:A;src:url(a.ttf)}}</style>\
         <span id=d>MMMMMMMM</span><script>{BOX}</script>"
    )) else {
        return;
    };
    t.js("window.before = w('d'); window.f = new FontFace('D', 'url(a.ttf)', { sizeAdjust: '200%', lineGapOverride: '0%' });\
          document.fonts.add(f); f.load()");
    for _ in 0..5 {
        t.settle().tick(100);
    }
    assert_eq!(t.js("[f.sizeAdjust, f.lineGapOverride, f.ascentOverride, f.status].join()"), "200%,0%,normal,loaded");
    assert_eq!(t.js("Math.abs(w('d') - 2 * before) <= 1"), "true");
    t.js("f.sizeAdjust = '100%'");
    t.settle();
    assert_eq!(t.js("Math.abs(w('d') - before) <= 1"), "true");
    // Las caras de las hojas enseñan lo de su regla.
    assert_eq!(
        t.js("const s = [...document.fonts].find(x => x.family === 'S'); [s.ascentOverride, s.sizeAdjust, s.descentOverride, s.variationSettings].join()"),
        "90%,110%,normal,normal"
    );
    // Un valor mal escrito deja la cara en `error` y el atributo vacio.
    t.js("window.g = new FontFace('E', 'url(a.ttf)', { sizeAdjust: '-1%' }); g.load().catch(e => window.e = e.name)");
    t.settle().tick(10);
    assert_eq!(t.js("[g.status, g.sizeAdjust, window.e].join()"), "error,,SyntaxError");
    // Y en una regla se descarta.
    assert_eq!(
        t.js("const sheet = document.getElementById('s').sheet; sheet.insertRule('@font-face { ascent-override: -1%; descent-override: 10px; line-gap-override: 5% }');\
              const d = sheet.cssRules[0].style; [d.getPropertyValue('ascent-override'), d.getPropertyValue('descent-override'), d.getPropertyValue('line-gap-override')].join()"),
        ",,5%"
    );
}

#[test]
fn feature_and_variation_descriptors_yield_to_the_element() {
    let Some(mut t) = page(&format!(
        "<!DOCTYPE html><style>\
         @font-face{{font-family:A;src:url(a.ttf)}}\
         @font-face{{font-family:K;src:url(a.ttf);font-feature-settings:'kern' 0}}\
         @font-face{{font-family:V;src:url(v.ttf)}}\
         @font-face{{font-family:N;src:url(v.ttf);font-variation-settings:'wdth' 75}}\
         body{{font-size:40px}} span{{white-space:nowrap}}\
         </style>\
         <span id=a style='font-family:A'>AVAVAVAVAV</span><br><span id=k style='font-family:K'>AVAVAVAVAV</span><br>\
         <span id=k1 style=\"font-family:K;font-feature-settings:'kern' 1\">AVAVAVAVAV</span><br>\
         <span id=v style='font-family:V'>MMMMMMMM</span><br><span id=n style='font-family:N'>MMMMMMMM</span><br>\
         <span id=n1 style=\"font-family:N;font-variation-settings:'wdth' 100\">MMMMMMMM</span><script>{BOX}</script>"
    )) else {
        return;
    };
    assert_eq!(t.js("[w('k') > w('a'), w('k1') === w('a'), w('n') < w('v'), w('n1') === w('v')].join()"), "true,true,true,true");
}
