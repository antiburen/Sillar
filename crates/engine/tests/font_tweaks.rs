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

#[test]
fn font_size_adjust_scales_every_face_to_the_same_measure() {
    let Some(mut t) = page(&format!(
        "<!DOCTYPE html><style>\
         @font-face{{font-family:L;src:local(Arial);size-adjust:200%}}\
         div{{font-size:100px;width:10ex}} .t{{font-family:Times New Roman}} .a{{font-family:Arial}} .l{{font-family:L}}\
         .five{{font-size-adjust:0.5}}\
         </style>\
         <div id=a class='a five'></div><div id=t class='t five'></div><div id=l class='l five'></div>\
         <div id=c class=a style='font-size-adjust:cap-height 0.7;width:10cap'></div>\
         <div id=h class=t style='font-size-adjust:ch-width 0.6;width:10ch'></div>\
         <div id=p class='a' style='font-size-adjust:from-font'><div id=k class=t></div></div><div id=plain class=a></div>\
         <script>{BOX}</script>"
    )) else {
        return;
    };
    // `ex` es la mitad del tamano en todas, tambien en la cara con `size-adjust`, que queda sin efecto.
    assert_eq!(t.js("['a','t','l'].map(w).join()"), "500,500,500");
    assert_eq!(t.js("['c','h'].map(w).join()"), "700,600");
    // `from-font` computa al numero de la primera fuente, que hereda: la Times del hijo mide lo que Arial.
    let yes = |t: &mut Test, js: &str| assert_eq!(t.js(js), "true", "{js}");
    yes(&mut t, "const v = +getComputedStyle(document.getElementById('p')).fontSizeAdjust; v > 0.5 && v < 0.54");
    yes(&mut t, "w('p') === w('plain') && w('k') === w('plain')");
    // El texto crece con la medida pedida, y `font` la devuelve a `none`.
    t.js("const e = document.createElement('span'); e.style.cssText = 'font: 100px Arial; white-space: nowrap'; e.textContent = 'MMMM'; e.id = 'm';\
          document.body.append(e); window.one = w('m'); e.style.fontSizeAdjust = 'ex-height 1'; window.two = w('m');");
    yes(&mut t, "two > 1.85 * one && two < 2 * one");
    assert_eq!(t.js("[e.style.fontSizeAdjust, e.style.font].join('|')"), "1|");
    assert_eq!(t.js("e.style.font = '100px Arial'; [e.style.fontSizeAdjust, getComputedStyle(e).fontSizeAdjust, w('m') === one].join()"), "none,none,true");
}

/// `oblique` no es `italic` (css-fonts-4 5.2): con una recta, la inclina; solo sin ella toma la
/// cursiva. `italic` usa la cursiva.
#[test]
fn oblique_slants_the_upright_face_instead_of_taking_the_italic() {
    let Some(mut t) = page(&format!(
        "<!DOCTYPE html><style>\
         @font-face{{font-family:P;src:local(Times New Roman)}}\
         @font-face{{font-family:P;font-style:italic;src:local(Times New Roman Italic)}}\
         @font-face{{font-family:I;font-style:italic;src:local(Times New Roman Italic)}}\
         span{{font-size:100px;white-space:nowrap}}\
         </style><span id=n style='font-family:Times New Roman'>affable fjord of</span><br>\
         <span id=so style='font-family:Times New Roman;font-style:oblique'>affable fjord of</span><br>\
         <span id=si style='font-family:Times New Roman;font-style:italic'>affable fjord of</span><br>\
         <span id=po style='font-family:P;font-style:oblique'>affable fjord of</span><br>\
         <span id=pi style='font-family:P;font-style:italic'>affable fjord of</span><br>\
         <span id=io style='font-family:I;font-style:oblique'>affable fjord of</span><script>{BOX}</script>"
    )) else {
        return;
    };
    // La cursiva de Times tiene otros avances: inclinar la recta no los cambia.
    assert_eq!(t.js("[w('si') < w('n'), w('so') === w('n'), w('po') === w('n'), w('pi') === w('si'), w('io') === w('si')].join()"), "true,true,true,true,true");
}

/// `font-synthesis` (css-fonts-4 2.8): lo que se prohibe simular no se simula, `oblique-only` deja
/// la cursiva sin oblicua que la supla y la abreviatura `font` no toca ninguna de las dos.
#[test]
fn font_synthesis_says_which_faces_may_be_faked() {
    // `R` solo tiene la recta; `O`, ademas, una oblicua de verdad (Arial, para reconocerla). `L`
    // se descarga, para ver que cara se pide.
    let Some(mut t) = page(&format!(
        "<!DOCTYPE html><style>\
         @font-face{{font-family:R;src:local(Times New Roman)}}\
         @font-face{{font-family:O;src:local(Times New Roman)}}\
         @font-face{{font-family:O;font-style:oblique;src:local(Arial)}}\
         @font-face{{font-family:L;src:url(a.ttf)}}\
         @font-face{{font-family:L;font-style:oblique;src:url(v.ttf)}}\
         span{{font-size:20px}} .b{{font-weight:bold}} .i{{font-style:italic}} .q{{font-style:oblique}}\
         </style>\
         <span class='b i' style='font-family:R;color:#000001'>x</span>\
         <span class='b i' style='font-family:R;color:#000002;font-synthesis:none'>x</span>\
         <span class='b i' style='font-family:R;color:#000003;font-synthesis:weight'>x</span>\
         <span class='b i' style='font-family:R;color:#000004;font-synthesis:style'>x</span>\
         <span class=i style='font-family:R;color:#000005;font-synthesis:oblique-only'>x</span>\
         <span class=q style='font-family:R;color:#000006;font-synthesis:oblique-only'>x</span>\
         <span class=i style='font-family:O;color:#000007;font-synthesis-style:none'>x</span>\
         <span class=i style='font-family:O;color:#000008;font-synthesis-style:oblique-only'>x</span>\
         <span class=q style='font-family:O;color:#000009;font-synthesis:none'>x</span>\
         <span class=i style='font-family:L;font-synthesis-style:oblique-only'>x</span>\
         <div id=p style='font-synthesis:none'><span id=c>x</span></div><script>{BOX}</script>"
    )) else {
        return;
    };
    let list = t.paint();
    let painted: Vec<String> = (1..=9)
        .map(|n| {
            let found = list.items.iter().find_map(|i| match i {
                sillar_gfx::Item::Glyphs { font, color, bold, italic, .. } if *color == sillar_gfx::Color::rgb(0, 0, n) => {
                    let family = list.fonts.get(font.0 as usize)?.names().family;
                    Some(format!("{}{}{}", &family[..1], if *bold { " b" } else { "" }, if *italic { " i" } else { "" }))
                }
                _ => None,
            });
            found.unwrap_or_default()
        })
        .collect();
    assert_eq!(painted, ["T b i", "T", "T b", "T i", "T", "T i", "A", "T", "A"]);
    assert_eq!(t.js("[...document.fonts].filter(f => f.family === 'L').map(f => f.status).join()"), "loaded,unloaded");

    let styles = "const s = getComputedStyle(c); [s.fontSynthesis, s.fontSynthesisWeight, s.fontSynthesisStyle].join('|')";
    assert_eq!(t.js(styles), "none|none|none");
    let written = "v => { c.style.fontSynthesis = ''; c.style.fontSynthesis = v; return c.style.fontSynthesis; }";
    assert_eq!(
        t.js(&format!("['oblique-only weight', 'style', 'none', 'weight small-caps', 'weight position', 'style oblique-only'].map({written}).join()")),
        "weight oblique-only,style,none,weight small-caps,,"
    );
    assert_eq!(
        t.js("c.style.fontSynthesis = 'style'; c.style.font = 'bold 12px serif'; [c.style.fontSynthesisWeight, c.style.fontSynthesisStyle].join()"),
        "none,auto"
    );
}

/// Un lienzo elige la cara y la inclina como la pagina: `oblique` no pide la cursiva, y lo que no
/// tiene cursiva ni oblicua se dibuja inclinado.
#[test]
fn a_canvas_slants_text_like_the_page_does() {
    let Some(mut t) = page("<!DOCTYPE html><canvas id=c width=200 height=200></canvas>") else {
        return;
    };
    t.js("const g = c.getContext('2d');\
          window.wide = f => { g.font = f; return g.measureText('affable fjord of').width; };\
          window.lean = (f, paint = '#000', op = 'fillText') => { g.clearRect(0, 0, 200, 200); g.font = f; g.lineWidth = 3; g.fillStyle = g.strokeStyle = paint; g[op]('l', 60, 150);\
              const d = g.getImageData(0, 0, 200, 200).data, rows = [];\
              for (let y = 0; y < 200; y++) for (let x = 0; x < 200; x++) if (d[(y * 200 + x) * 4 + 3] > 128) { rows.push(x); break; }\
              return rows[2] - rows[rows.length - 3]; };");
    t.js("window.flat = (() => { const p = g.createLinearGradient(0, 0, 200, 0); p.addColorStop(0, '#000'); p.addColorStop(1, '#000'); return p; })()");
    let yes = |t: &mut Test, js: &str| assert_eq!(t.js(js), "true", "{js}");
    // Con un degradado o trazadas, las letras se dibujan por su contorno, que tambien se inclina.
    yes(&mut t, "Math.abs(lean('100px Tahoma', '#000', 'strokeText')) <= 2 && lean('italic 100px Tahoma', '#000', 'strokeText') >= 10");
    yes(&mut t, "Math.abs(lean('100px Tahoma', flat)) <= 2 && lean('italic 100px Tahoma', flat) >= 10");
    yes(&mut t, "wide('italic 100px Times New Roman') < wide('100px Times New Roman')");
    yes(&mut t, "wide('oblique 100px Times New Roman') === wide('100px Times New Roman')");
    yes(&mut t, "Math.abs(lean('100px Arial')) <= 2 && lean('oblique 100px Arial') >= 10");
    // Tahoma no trae cursiva.
    yes(&mut t, "Math.abs(lean('100px Tahoma')) <= 2 && lean('italic 100px Tahoma') >= 10");
    assert_eq!(t.js("g.font = 'oblique 12px serif'; g.font"), "oblique 12px serif");
}

/// Una cara sin negrita se engorda tambien donde las letras se dibujan por su contorno: un lienzo
/// con degradado, un texto girado y `background-clip: text`.
#[test]
fn a_faked_bold_shows_where_letters_are_drawn_from_outlines() {
    let Some(mut t) = page(
        "<!DOCTYPE html><style>body{margin:0}@font-face{font-family:R;src:local(Times New Roman)}\
         div{position:absolute;left:0;top:0;width:100px;font:100px R;color:transparent;\
         background:linear-gradient(black,black);background-clip:text}canvas{margin-top:200px}</style>\
         <div id=d>l</div><canvas id=c width=200 height=200></canvas>",
    ) else {
        return;
    };
    let clipped = |t: &mut Test| {
        let px = raster(&t.paint(), 100, 150);
        px.chunks(4).filter(|p| p[2] < 128).count()
    };
    let thin = clipped(&mut t);
    t.js("d.style.fontWeight = 'bold'");
    t.settle();
    let thick = clipped(&mut t);
    assert!(thin > 100 && thick * 5 > thin * 6, "{thin} {thick}");

    t.js("const g = c.getContext('2d'), flat = g.createLinearGradient(0, 0, 200, 0);\
          flat.addColorStop(0, '#000'); flat.addColorStop(1, '#000');\
          window.ink = (weight, paint, turn) => { g.resetTransform(); g.clearRect(0, 0, 200, 200);\
              g.translate(60, 150); g.rotate(turn); g.font = weight + ' 100px R'; g.fillStyle = paint; g.fillText('l', 0, 0);\
              return g.getImageData(0, 0, 200, 200).data.reduce((n, v, i) => i % 4 === 3 ? n + v : n, 0); };");
    let yes = |t: &mut Test, js: &str| assert_eq!(t.js(js), "true", "{js}");
    yes(&mut t, "ink('bold', flat, 0) > 1.2 * ink('normal', flat, 0)");
    yes(&mut t, "ink('bold', '#000', 0.3) > 1.2 * ink('normal', '#000', 0.3)");
}

/// Sin `smcp` (Tahoma no lo trae) las versalitas se simulan con las mayusculas al 70 % (css-fonts-4 6.6): las de las
/// minusculas y, con `all-small-caps`, tambien las otras; lo que no tiene caja no cambia. Con
/// `smcp` son las de la fuente.
#[test]
fn small_caps_are_made_from_capitals_where_the_font_has_none() {
    let Some(mut t) = page(&format!(
        "<!DOCTYPE html><style>body{{font:100px Tahoma}} span{{white-space:nowrap}} .s{{font-variant:small-caps}}\
         .a{{font-variant:all-small-caps}} .k{{font-size:70px}}</style>\
         <span id=s class=s>Ab1.</span><br><span id=big>A1.</span><span id=sm class=k>B</span><br>\
         <span id=all class=a>Ab1.</span><br><span id=caps class=k>AB</span><span id=rest>1.</span><br>\
         <span id=off class=s style='font-synthesis-small-caps:none'>Ab</span><span id=plain>Ab</span><br>\
         <span id=pe style='font-variant:petite-caps'>Ab1.</span><span id=ti style='font-variant:titling-caps'>Ab</span>\
         <span id=un style='font-variant:unicase'>Ab</span><span id=a1>A</span><span id=a7 class=k>A</span><span id=b1>b</span><br>\
         <span id=ss class=s>a\u{df}b</span><span id=ss7 class=k>ASSB</span><br>\
         <canvas id=c></canvas><script>{BOX}</script>"
    )) else {
        return;
    };
    let yes = |t: &mut Test, js: &str| assert_eq!(t.js(js), "true", "{js}");
    let near = "window.near = (a, b) => Math.abs(a - b) <= 1;";
    t.js(near);
    yes(&mut t, "near(w('s'), w('big') + w('sm'))");
    yes(&mut t, "near(w('all'), w('caps') + w('rest'))");
    yes(&mut t, "w('off') === w('plain') && w('pe') === w('s') && w('ti') === w('plain')");
    yes(&mut t, "near(w('un'), w('a7') + w('b1'))");
    // La mayuscula de la eszett son dos, y lo que se mide de cada letra sigue en su sitio.
    yes(
        &mut t,
        "const x = ss.getBoundingClientRect(), r = new Range(); r.setStart(ss.firstChild, 2); r.setEnd(ss.firstChild, 3);\
          near(w('ss'), w('ss7')) && near(r.getBoundingClientRect().right, x.right) && r.getBoundingClientRect().width > 40",
    );
    // La linea no encoge.
    yes(&mut t, "h('s') === h('plain')");
    t.js("const g = c.getContext('2d'); window.wide = (f, s) => { g.font = f; return g.measureText(s).width; };");
    yes(&mut t, "near(wide('small-caps 100px Tahoma', 'Ab'), wide('100px Tahoma', 'A') + wide('70px Tahoma', 'B'))");
    assert_eq!(t.js("g.font = 'small-caps 100px Tahoma'; g.fontVariantCaps"), "small-caps");
    yes(&mut t, "g.font = '100px Tahoma'; g.fontVariantCaps = 'all-small-caps'; near(g.measureText('Ab').width, wide('70px Tahoma', 'AB'))");
    assert_eq!(t.js("g.font = '100px Tahoma'; g.fontVariantCaps"), "normal");

    // Calibri trae las suyas: se piden y no se simula nada.
    t.js("for (const e of [s, plain]) e.style.fontFamily = 'Calibri'; off.style.fontFamily = 'Calibri';");
    let list = t.paint();
    let sizes: Vec<f32> = list
        .items
        .iter()
        .filter_map(|i| match i {
            sillar_gfx::Item::Glyphs { font, size, .. } if list.fonts.get(font.0 as usize)?.names().family.starts_with("Calibri") => Some(*size),
            _ => None,
        })
        .collect();
    if sizes.is_empty() {
        omitida("sin Calibri en el sistema");
        return;
    }
    assert!(sizes.iter().all(|&s| s == 100.0), "{sizes:?}");
    // La fuente las tiene, asi que `font-synthesis-small-caps: none` no las quita.
    yes(&mut t, "off.textContent = s.textContent; w('off') === w('s')");

    let written = "v => { s.style.fontSynthesis = ''; s.style.fontSynthesis = v; return s.style.fontSynthesis; }";
    assert_eq!(
        t.js(&format!("['small-caps weight', 'small-caps oblique-only weight', 'small-caps', 'none small-caps'].map({written}).join()")),
        "weight small-caps,weight oblique-only small-caps,small-caps,"
    );
}

/// Lo escrito descompuesto se pinta con el caracter compuesto, y con la cara que lo tenga aunque su
/// `unicode-range` no tenga las marcas sueltas (css-fonts-4 5.3).
#[test]
fn a_decomposed_letter_takes_the_face_that_has_the_composed_one() {
    let Some(mut t) = page(&format!(
        "<!DOCTYPE html><style>@font-face{{font-family:V;src:local(Tahoma);unicode-range:U+1EA0-1EF9}}\
         span{{font:100px V, Times New Roman;white-space:nowrap}} #a,#b{{font-family:Tahoma}}</style>\
         <span id=a>e\u{301}x</span><br><span id=b>\u{e9}x</span><br>\
         <span style='color:#000001'>e\u{323}\u{302}</span><script>{BOX}</script>"
    )) else {
        return;
    };
    assert_eq!(t.js("w('a') === w('b')"), "true");
    let list = t.paint();
    let painted: Vec<(String, usize)> = list
        .items
        .iter()
        .filter_map(|i| match i {
            sillar_gfx::Item::Glyphs { font, color, glyphs, .. } if *color == sillar_gfx::Color::rgb(0, 0, 1) => {
                Some((list.fonts.get(font.0 as usize)?.names().family, glyphs.len()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(painted, [("Tahoma".to_string(), 1)]);
}
