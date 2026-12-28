//! `shape-outside`, `shape-margin` y `shape-image-threshold`: las lineas rodean la forma del
//! flotado, no su caja.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::{RequestMode, ResponseHead};

/// Donde empieza (o, con `end`, acaba) cada caja `.l` de la pagina, redondeado.
fn edges(t: &mut Test, end: bool) -> String {
    let side = if end { "right" } else { "left" };
    t.js(&format!("[...document.querySelectorAll('.l')].map(e => Math.round(e.getBoundingClientRect().{side})).join()"))
}

/// Un contenedor de 200 px con el flotado `#f` de 100×100 y `lines` lineas de una caja de 20 px de
/// alto.
fn page(float: &str, lines: usize, extra: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }} #c {{ width: 200px; line-height: 0 }} \
         #f {{ float: left; width: 100px; height: 100px; {float} }} .l {{ display: inline-block; width: 90px; height: 20px; vertical-align: top }} {extra}</style>\
         <div id=c><div id=f></div>{}</div>",
        "<span class=l></span><br>".repeat(lines)
    )
}

fn starts(float: &str) -> String {
    let mut t = Test::scripted();
    t.load(&page(float, 5, ""));
    edges(&mut t, false)
}

#[test]
fn lines_wrap_around_basic_shapes_and_boxes() {
    assert_eq!(starts(""), "100,100,100,100,100");
    // En cada franja, el punto de la forma que mas sale.
    assert_eq!(starts("shape-outside: circle()"), "90,99,100,99,90");
    assert_eq!(starts("shape-outside: ellipse(25px 50px at 25px 50px)"), "45,49,50,49,45");
    assert_eq!(starts("shape-outside: polygon(0 0, 100px 100px, 0 100px)"), "20,40,60,80,100");
    assert_eq!(starts("shape-outside: path('M0 0 L100 100 L0 100Z')"), "20,40,60,80,100");
    assert_eq!(starts("shape-outside: shape(from 0 0, line to 100px 100px, line to 0 100px, close)"), "20,40,60,80,100");
    assert_eq!(starts("shape-outside: inset(20px 40px 40px 10px)"), "0,60,60,0,0");
    assert_eq!(starts("shape-outside: rect(20px 60px 60px 10px)"), "0,60,60,0,0");
    assert_eq!(starts("shape-outside: xywh(10px 20px 50px 40px)"), "0,60,60,0,0");
    // La caja contra la que se miden los porcentajes y las cajas solas.
    let boxed = "width: 60px; height: 60px; padding: 10px; border: 0 solid; border-width: 5px; margin: 5px;";
    assert_eq!(starts(&format!("{boxed} shape-outside: content-box")), "0,80,80,80,0");
    assert_eq!(starts(&format!("{boxed} shape-outside: padding-box")), "90,90,90,90,90");
    assert_eq!(starts(&format!("{boxed} shape-outside: border-box")), "95,95,95,95,95");
    assert_eq!(starts(&format!("{boxed} shape-outside: inset(0 50% 0 0) content-box")), "0,50,50,50,0");
    assert_eq!(starts("border-radius: 50%; shape-outside: border-box"), "90,99,100,99,90");
}

#[test]
fn shape_margin_grows_the_shape_up_to_the_margin_box() {
    // Un rectangulo de 40×40 en la esquina: con 10 px de margen, esquinas redondas.
    let square = "shape-outside: inset(0 60px 60px 0); shape-margin: 10px";
    assert_eq!(starts(square), "50,50,50,0,0");
    assert_eq!(starts("shape-outside: circle(20px at 20px 20px); shape-margin: 500px"), "100,100,100,100,100");
    // En porcentaje del ancho del contenedor (200 px).
    assert_eq!(starts("shape-outside: inset(0 60px 60px 0); shape-margin: 5%"), "50,50,50,0,0");
    assert_eq!(starts("shape-outside: circle(0px); shape-margin: 30px"), starts("shape-outside: circle(30px)"));
}

#[test]
fn a_right_float_and_right_to_left_text_mirror_the_shape() {
    let mut t = Test::scripted();
    let float = "float: right; shape-outside: polygon(100% 0, 100% 100%, 0 100%)";
    t.load(&page(float, 5, ""));
    assert_eq!(edges(&mut t, false), "0,0,0,0,0");
    t.load(&page(float, 5, "#c { direction: rtl }"));
    assert_eq!(edges(&mut t, true), "180,160,140,120,100");
    t.load(&page("shape-outside: polygon(0 0, 100px 100px, 0 100px)", 5, "#c { direction: rtl }"));
    assert_eq!(edges(&mut t, true), "200,200,200,200,200");
}

#[test]
fn vertical_writing_turns_the_shape() {
    let mut t = Test::scripted();
    // En `vertical-rl` las lineas bajan y avanzan hacia la izquierda; el flotado `left` queda arriba
    // a la derecha y la forma se mide en sus coordenadas fisicas.
    t.load(
        "<!DOCTYPE html><style>body { margin: 0 } #c { writing-mode: vertical-rl; width: 200px; height: 200px; line-height: 0 } \
         #f { float: left; width: 100px; height: 100px; shape-outside: polygon(100% 0, 100% 100%, 0 0) } \
         .l { display: inline-block; width: 20px; height: 90px; vertical-align: top }</style>\
         <div id=c><div id=f></div><span class=l></span><br><span class=l></span><br><span class=l></span></div>",
    );
    // Cada linea empieza donde llega la forma en su franja, de derecha a izquierda.
    let tops = t.js("[...document.querySelectorAll('.l')].map(e => Math.round(e.getBoundingClientRect().top)).join()");
    assert_eq!(tops, "100,80,60");
}

#[test]
fn shapes_work_inside_columns() {
    let mut t = Test::scripted();
    t.load(&page("shape-outside: polygon(0 0, 100px 100px, 0 100px)", 5, "#c { columns: 2; column-gap: 0; width: 400px; height: 100px }"));
    assert_eq!(edges(&mut t, false), "20,40,60,80,100");
}

#[test]
fn gradients_give_shapes_by_alpha() {
    // En vertical, lo que solo ocupa la ultima fila llega hasta ella.
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body { margin: 0; font-size: 10px; line-height: 1 } #c { writing-mode: vertical-rl; width: 200px; height: 200px }
         #f { float: left; width: 20px; height: 100px; shape-outside: linear-gradient(to bottom, transparent 99px, black 99px) }</style>
         <div id=c><div id=f></div><span id=s>x</span></div>",
    );
    assert_eq!(t.js("String(s.getBoundingClientRect().top)"), "100");
    let half = "shape-outside: linear-gradient(to right, black 50%, transparent 50%)";
    assert_eq!(starts(half), "50,50,50,50,50");
    let faint = "shape-outside: linear-gradient(to right, black 30%, rgb(0 0 0 / 0.4) 30% 60%, transparent 60%)";
    assert_eq!(starts(faint), "60,60,60,60,60");
    assert_eq!(starts(&format!("{faint}; shape-image-threshold: 0.5")), "30,30,30,30,30");
    assert_eq!(starts(&format!("{faint}; shape-image-threshold: 50%; shape-margin: 7px")), "37,37,37,37,37");
}

/// Un PNG de 10×10 opaco en su mitad izquierda.
fn half_png() -> Vec<u8> {
    let px: Vec<u8> = (0..100).flat_map(|i| [0, 0, 0, if i % 10 < 5 { 255 } else { 0 }]).collect();
    sillar_image::encode_png(10, 10, &px, sillar_image::PixelFormat::Straight).unwrap()
}

#[test]
fn an_image_of_the_page_shapes_by_alpha_and_relays_out_when_it_arrives() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/half.png", "image/png", half_png());
    t.load(&page("shape-outside: url(half.png)", 5, ""));
    assert_eq!(edges(&mut t, false), "50,50,50,50,50");
    let asked = t.host.requests.iter().find(|r| r.1.url.ends_with("half.png")).unwrap();
    assert_eq!(asked.1.mode, RequestMode::Cors);
    assert_eq!(t.js("getComputedStyle(f).shapeOutside"), "url(\"https://example.test/dir/half.png\")");
}

#[test]
fn an_image_the_page_may_not_read_does_not_shape_anything() {
    let url = "https://other.test/half.png";
    let mut t = Test::scripted();
    t.host.doc_url = "https://example.test/dir/page.html".into();
    // El `<img>` la pide sin CORS y la recibe (opaca); la forma la pide con CORS y el navegador se
    // la niega. La copia opaca no sirve para la forma.
    let html = page(&format!("shape-outside: url({url})"), 5, "img { position: absolute; top: 300px }") + &format!("<img src={url}>");
    // Las peticiones de la imagen las contesta la prueba.
    t.host.stalled.push(url.into());
    t.load_pending(&html);
    let mut modes = Vec::new();
    for (id, req) in t.host.requests.clone() {
        if req.url != url {
            continue;
        }
        modes.push(req.mode);
        if req.mode == RequestMode::Cors {
            t.page.fetch_end(&mut t.host, id, false);
        } else {
            let head = ResponseHead { status: 200, content_type: "image/png".into(), opaque: true, ..ResponseHead::default() };
            t.page.fetch_response(&mut t.host, id, &head);
            t.page.fetch_data(&mut t.host, id, &half_png());
            t.page.fetch_end(&mut t.host, id, true);
        }
    }
    modes.sort_by_key(|m| *m == RequestMode::Cors);
    assert_eq!(modes, [RequestMode::NoCors, RequestMode::Cors]);
    for _ in 0..5 {
        t.tick(20);
        t.paint();
    }
    assert_eq!(t.js("document.querySelector('img').naturalWidth"), "10");
    assert_eq!(edges(&mut t, false), "100,100,100,100,100");
}

#[test]
fn changing_the_shape_relays_out_and_computed_values_are_given() {
    let mut t = Test::scripted();
    t.load(&page("", 5, ""));
    assert_eq!(t.js("getComputedStyle(f).shapeOutside + ' ' + getComputedStyle(f).shapeMargin + ' ' + getComputedStyle(f).shapeImageThreshold"), "none 0px 0");
    t.js("f.style.shapeOutside = 'inset(0 50px 0 0) border-box'");
    assert_eq!(edges(&mut t, false), "50,50,50,50,50");
    assert_eq!(t.js("getComputedStyle(f).shapeOutside"), "inset(0px 50px 0px 0px) border-box");
    t.js("f.style.shapeMargin = '1em'");
    assert_eq!(edges(&mut t, false), "66,66,66,66,66");
    t.js("f.style.shapeOutside = 'margin-box'; f.style.shapeImageThreshold = '150%'");
    assert_eq!(edges(&mut t, false), "100,100,100,100,100");
    assert_eq!(t.js("getComputedStyle(f).shapeImageThreshold + ' ' + CSS.supports('shape-outside', 'circle() margin-box')"), "1 true");
}

#[test]
fn a_polygon_over_the_cap_is_ignored() {
    let points = |n: usize| (0..n).map(|i| format!("{}px {}px", i % 7, i % 11)).collect::<Vec<_>>().join(",");
    let mut t = Test::scripted();
    t.load(&page("", 5, ""));
    t.js(&format!("f.style.shapeOutside = 'polygon({})'", points(100)));
    assert_eq!(edges(&mut t, false).split(',').next(), Some("6"));
    t.js(&format!("f.style.shapeOutside = 'polygon({})'", points(20_000)));
    assert_eq!(edges(&mut t, false), "100,100,100,100,100");
}

/// Cada flotado guarda su contorno: pasado el tope de la pagina, los demas se rodean por su caja.
#[test]
fn shapes_stop_being_applied_when_the_page_holds_too_many_edges() {
    let points = (0..16_000).map(|i| format!("{}px {}px", i % 7, i % 11)).collect::<Vec<_>>().join(",");
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }} .c {{ width: 200px; line-height: 0; height: 20px }} \
         .f {{ float: left; clear: left; width: 100px; height: 20px; shape-outside: polygon({points}) }} \
         .l {{ display: inline-block; width: 90px; height: 20px; vertical-align: top }}</style>{}",
        "<div class=f></div><div class=c><span class=l></span></div>".repeat(70)
    ));
    let starts = edges(&mut t, false);
    let starts: Vec<&str> = starts.split(',').collect();
    assert_eq!((starts[0], starts[64], starts[65], starts[69]), ("6", "6", "100", "100"));
}

#[test]
fn an_image_larger_than_the_box_is_shrunk_to_it() {
    let px: Vec<u8> = (0..400 * 400).flat_map(|i| [0, 0, 0, if i % 400 < 100 { 255 } else { 0 }]).collect();
    let png = sillar_image::encode_png(400, 400, &px, sillar_image::PixelFormat::Straight).unwrap();
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/quarter.png", "image/png", png);
    t.load(&page("shape-outside: url(quarter.png)", 5, ""));
    assert_eq!(edges(&mut t, false), "25,25,25,25,25");
}

/// Coordenadas que se salen de `f32`: partir esas curvas no acababa nunca.
#[test]
fn a_path_with_enormous_coordinates_ends() {
    let curves = "C 3e38 3e38 -3e38 -3e38 0 0 ".repeat(16_000);
    let mut t = Test::scripted();
    t.load(&page("", 5, ""));
    t.js(&format!("f.style.shapeOutside = 'path(\"M 0 0 {curves}\")'"));
    assert_eq!(edges(&mut t, false).split(',').count(), 5);
}
