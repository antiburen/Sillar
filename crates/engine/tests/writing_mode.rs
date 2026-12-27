//! Escritura vertical (`vertical-rl` y `sideways-rl`): cajas, medidas, pintado, clic y lo que ven
//! los scripts.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// Pagina sin margen con `$(id)`, `r(id)` (su rectangulo) y `cs(id, ...)` (valores computados).
fn page(body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style>body{{margin:0;font:20px/30px monospace}} .v{{writing-mode:vertical-rl}}</style><body>{body}
         <script>var $ = id => document.getElementById(id);
         var r = id => {{ const b = $(id).getBoundingClientRect(); return [b.x, b.y, b.width, b.height].map(v => Math.round(v * 10) / 10).join(' ') }};
         var cs = (id, ...p) => {{ const s = getComputedStyle($(id)); return p.map(n => s[n]).join(' ') }};</script>"
    ));
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    t
}

fn rects(t: &mut Test, ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| t.js(&format!("r('{id}')"))).collect()
}

#[test]
fn blocks_stack_from_right_to_left() {
    let mut t = page(
        "<div id=v class=v style='height:200px'><div id=a style='width:30px'></div>
         <div id=b style='width:40px;margin-right:5px;height:50%'></div></div><div id=after style='height:10px'></div>",
    );
    assert_eq!(rects(&mut t, &["v", "a", "b", "after"]), ["0 0 75 200", "45 0 30 200", "0 0 40 100", "0 200 800 10"]);
    // Un script ve lo fisico, tambien lo que se resolvio en el otro eje.
    assert_eq!(t.js("cs('b', 'width', 'height', 'marginRight', 'marginTop', 'writingMode')"), "40px 100px 5px 0px vertical-rl");
    assert_eq!(t.js("cs('a', 'blockSize', 'inlineSize')"), "30px 200px");
    assert_eq!(t.js("[$('v').offsetWidth, $('b').offsetLeft, $('b').clientHeight].join(' ')"), "75 0 100");
}

#[test]
fn margins_and_borders_keep_their_physical_side() {
    let mut t = page(
        "<div class=v style='width:100px;height:200px'><div id=m style='width:30px;height:50px;margin:auto 0;border-top:4px solid;padding-left:6px'></div></div>
         <div id=w class=v style='height:100px;width:max-content'><div id=c style='width:10px;margin-left:auto;margin-right:3px'></div></div>",
    );
    // Los margenes automaticos del eje en linea, aqui el vertical, centran.
    assert_eq!(t.js("r('m')"), "64 73 36 54");
    assert_eq!(t.js("cs('m', 'marginTop', 'marginBottom', 'borderTopWidth', 'paddingLeft', 'width', 'height')"), "73px 73px 4px 6px 30px 50px");
    assert_eq!(rects(&mut t, &["w", "c"]), ["0 200 13 100", "0 200 10 100"]);
}

#[test]
fn text_runs_downwards_and_answers_to_clicks() {
    let mut t = page("<div id=v class=v style='height:300px'><a id=s onclick=\"console.log('si')\">abcd</a><br>ef</div>");
    let got = t.js("r('v') + '|' + r('s')");
    let (v, s) = got.split_once('|').unwrap();
    assert_eq!(v, "0 0 60 300", "dos lineas de 30px");
    let s: Vec<f32> = s.split(' ').map(|n| n.parse().unwrap()).collect();
    // La primera linea es la de la derecha.
    assert!(s[0] >= 30.0 && s[0] + s[2] <= 60.0 && s[1] == 0.0 && s[3] > s[2] * 1.5, "{s:?}");
    let (x, y) = (s[0] + s[2] / 2.0, s[1] + s[3] - 2.0);
    t.click(x as i32, y as i32);
    assert_eq!(t.logs(), ["si"]);
    assert_eq!(t.js(&format!("document.elementFromPoint({x}, {y}).id")), "s");
}

/// Caja de los pixeles que no son blancos, como (x0, y0, x1, y1).
fn ink(pixels: &[u8]) -> (u32, u32, u32, u32) {
    let mut b = (W, H, 0, 0);
    for y in 0..H {
        for x in 0..W {
            let at = 4 * (y * W + x) as usize;
            if pixels[at..at + 3] != [255, 255, 255] {
                b = (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1));
            }
        }
    }
    b
}

fn drawn(t: &mut Test) -> (u32, u32, u32, u32) {
    let list = t.paint();
    ink(&raster(&list, W, H))
}

#[test]
fn a_vertical_line_is_the_horizontal_one_turned() {
    let text = "<span style='text-decoration:underline;background:#ff0;border-bottom:3px solid #000'>ajA</span>";
    let turned = "<span style='text-decoration:underline;background:#ff0;border-left:3px solid #000'>ajA</span>";
    let shadow = "text-shadow:7px 2px #000;color:#00f";
    let flat = drawn(&mut page(&format!("<div style='width:200px;{shadow}'>{text}</div>")));
    // La sombra es de la pagina: en la linea girada, (7, 2) es lo que en la derecha seria (2, -7).
    // Baja `TOP` para que la sombra, que sube 7 px, no se corte por arriba con ninguna fuente.
    const TOP: i64 = 10;
    let flat_shadow = drawn(&mut page(&format!("<div style='margin-top:{TOP}px;width:200px;text-shadow:2px -7px #000;color:#00f'>{text}</div>")));
    let vertical = drawn(&mut page(&format!("<div class=v style='width:30px;height:200px;{shadow}'>{turned}</div>")));
    // (u, v) de la linea derecha es (30 - v, u) de la columna.
    let (u0, v0, u1, v1) = flat_shadow;
    let expected = (30 + TOP - i64::from(v1), u0, 30 + TOP - i64::from(v0), u1);
    let near = |a: i64, b: u32| (a - i64::from(b)).abs() <= 1;
    assert!(
        near(expected.0.max(0), vertical.0) && near(expected.1.into(), vertical.1) && near(expected.2, vertical.2) && near(expected.3.into(), vertical.3),
        "derecha {flat:?}, con la sombra girada {flat_shadow:?}, vertical {vertical:?}"
    );
}

#[test]
fn changing_the_writing_mode_from_script_moves_everything_and_back() {
    let mut t =
        page("<div id=v style='height:200px;width:120px'><div id=a style='width:30px;height:20px'></div><div id=b style='width:30px;height:20px'></div></div>");
    let flat = ["0 0 30 20", "0 20 30 20"];
    assert_eq!(rects(&mut t, &["a", "b"]), flat);
    t.js("$('v').className = 'v'");
    t.tick(16);
    assert_eq!(rects(&mut t, &["a", "b"]), ["90 0 30 20", "60 0 30 20"]);
    t.js("$('a').style.width = '50px'");
    t.tick(16);
    assert_eq!(rects(&mut t, &["a", "b"]), ["70 0 50 20", "40 0 30 20"]);
    t.js("$('v').className = ''; $('a').style.width = '30px'");
    t.tick(16);
    assert_eq!(rects(&mut t, &["a", "b"]), flat);
    t.js("$('v').style.writingMode = 'sideways-rl'");
    t.tick(16);
    assert_eq!(rects(&mut t, &["a", "b"]), ["90 0 30 20", "60 0 30 20"]);
}

#[test]
fn upright_text_keeps_the_block_horizontal_until_it_leaves() {
    let mut t = page("<div id=v class=v style='height:200px;width:120px'><div id=a style='width:30px;height:20px'></div><p id=p style='margin:0'>ab</p></div>");
    let turned = "90 0 30 20";
    assert_eq!(t.js("r('a')"), turned);
    t.js("$('p').textContent = 'ab\\u65e5'");
    t.tick(16);
    assert_eq!(t.js("r('a')"), "0 0 30 20");
    t.js("$('p').firstChild.data = 'abc'");
    t.tick(16);
    assert_eq!(t.js("r('a')"), turned);
    // `sideways-rl` tumba tambien esas letras.
    t.js("$('p').textContent = '\\u65e5'; $('v').style.writingMode = 'sideways-rl'");
    t.tick(16);
    assert_eq!(t.js("r('a')"), turned);
}

#[test]
fn what_is_not_turned_stays_as_without_writing_mode() {
    for (style, inside) in [
        ("writing-mode:vertical-lr", ""),
        ("writing-mode:vertical-rl;text-orientation:upright", ""),
        ("writing-mode:vertical-rl;overflow:auto", ""),
        ("writing-mode:vertical-rl;columns:2", ""),
        ("writing-mode:vertical-rl", "<table style='border-collapse:collapse'><tr><td>a</table>"),
        ("writing-mode:vertical-rl", "<div style='overflow:hidden'>a</div>"),
        ("writing-mode:horizontal-tb", "<table style='border-collapse:collapse'><tr style='writing-mode:vertical-rl'><td style='height:50px'>ab cd</table>"),
    ] {
        let html = |s: &str| format!("<div style='height:100px;width:300px;{s}'><div id=a style='width:30px;height:20px'></div>{inside}</div>");
        assert_eq!(page(&html(style)).js("r('a')"), "0 0 30 20", "{style} {inside}");
    }
    // El modo del documento todavia no se gira.
    let mut t = page("<div id=a style='width:30px;height:20px'></div><script>document.documentElement.style.writingMode = 'vertical-rl'</script>");
    assert_eq!(t.js("r('a')"), "0 0 30 20");
}

#[test]
fn a_box_that_takes_the_place_of_a_turned_one_paints_with_its_own_style() {
    let mut t = page("<div id=host></div>");
    let mut fresh = page("<div id=host><div style='width:40px;height:10px;border-top:6px solid #00f;background:#f00'></div></div>");
    t.js("$('host').innerHTML = '<div class=v style=\"height:50px\"><div style=\"width:40px;border-right:6px solid #0f0\"></div></div>'");
    t.tick(16);
    t.paint();
    t.js("$('host').innerHTML = ''");
    t.tick(16);
    t.paint();
    t.js("$('host').innerHTML = '<div style=\"width:40px;height:10px;border-top:6px solid #00f;background:#f00\"></div>'");
    t.tick(16);
    let (a, b) = (t.paint(), fresh.paint());
    assert_eq!(raster(&a, W, H), raster(&b, W, H));
}

#[test]
fn a_repaint_of_part_of_a_turned_line_matches_the_whole_one() {
    let html = |color: &str| format!("<div class=v style='height:300px;margin-left:40px'>uno <span id=s style='color:{color}'>dos</span> tres</div>");
    let mut t = page(&html("#000"));
    let before = raster(&t.paint(), W, H);
    t.js("$('s').style.color = '#f00'");
    t.tick(16);
    let after = raster(&t.paint(), W, H);
    assert_ne!(before, after);
    assert_eq!(after, raster(&page(&html("#f00")).paint(), W, H));
}

#[test]
fn horizontal_islands_and_absolutes_across_the_turn() {
    let mut t = page(
        "<div id=o style='position:relative;width:400px;height:300px'>
           <div class=v style='width:200px;height:150px;margin-left:10px'>
             <div id=abs style='position:absolute;right:5px;bottom:7px;width:20px;height:10px'></div>
             <div id=h style='writing-mode:horizontal-tb;width:120px'>
               <div id=in style='width:50px;height:20px'></div>
               <div class=v style='height:60px'><div id=deep style='width:15px'></div></div>
             </div>
             <div id=n style='width:10px'></div>
           </div>
           <div class=v id=cb style='position:absolute;left:0;top:200px;width:100px;height:80px'>
             <div style='writing-mode:horizontal-tb'><div id=far style='position:absolute;left:3px;top:4px;width:10px;height:10px'></div></div>
           </div>
         </div>",
    );
    // El bloque contenedor del absoluto esta fuera del giro: va como fuera de el.
    assert_eq!(t.js("r('abs')"), "375 283 20 10");
    assert_eq!(rects(&mut t, &["h", "in", "deep", "n"]), ["90 0 120 80", "90 0 50 20", "90 20 15 60", "80 0 10 150"]);
    // Y este lo tiene dentro de un subarbol vertical, del otro lado del giro.
    assert_eq!(rects(&mut t, &["cb", "far"]), ["0 200 100 80", "3 204 10 10"]);
}

#[test]
fn ranges_the_caret_and_selections_run_down_a_turned_line() {
    let mut t = page("<div class=v style='height:300px;width:30px'><span id=s>abcdef</span></div>");
    let part = |from: u32, to: u32| {
        format!(
            "var g = document.createRange(); g.setStart($('s').firstChild, {from}); g.setEnd($('s').firstChild, {to}); var b = g.getBoundingClientRect(); [b.x, b.y, b.width, b.height].join(' ')"
        )
    };
    let read = |t: &mut Test, js: &str| -> Vec<f32> { t.js(js).split(' ').map(|n| n.parse().unwrap()).collect() };
    let (first, rest) = (read(&mut t, &part(0, 3)), read(&mut t, &part(3, 6)));
    let whole = read(&mut t, &part(0, 6));
    // Dos trozos seguidos hacia abajo, del ancho de la linea.
    assert!(first[1] == 0.0 && (first[3] - whole[3] / 2.0).abs() < 1.0 && (rest[1] - first[3]).abs() < 1.0, "{first:?} {rest:?} {whole:?}");
    assert!(first[0] == whole[0] && first[2] == whole[2] && whole[3] > whole[2] * 2.0, "{first:?} {whole:?}");
    // El punto bajo el cursor es el que corresponde.
    let (x, y) = (whole[0] + whole[2] / 2.0, rest[1] + 1.0);
    assert_eq!(t.js(&format!("var p = document.caretRangeFromPoint({x}, {y}); p.startOffset + ' ' + p.startContainer.data")), "3 abcdef");
    // La seleccion se pinta sobre las mismas letras.
    let plain = raster(&t.paint(), W, H);
    t.js(&format!("{}; getSelection().addRange(g)", part(0, 3)));
    t.tick(16);
    let marked = raster(&t.paint(), W, H);
    let mut changed = vec![255; plain.len()];
    for (k, (a, b)) in plain.chunks(4).zip(marked.chunks(4)).enumerate() {
        if a != b {
            changed[4 * k..4 * k + 3].fill(0);
        }
    }
    let (x0, y0, x1, y1) = ink(&changed);
    assert!(
        y0 <= 1 && (y1 as f32 - first[3]).abs() <= 1.5 && (x0 as f32 - first[0]).abs() <= 1.5 && ((x1 - x0) as f32 - first[2]).abs() <= 2.0,
        "{:?} {first:?}",
        (x0, y0, x1, y1)
    );
}

#[test]
fn the_caret_lies_across_a_turned_line() {
    let mut t = page("<div id=e class=v contenteditable style='height:300px;width:30px;outline:none;color:#fff;caret-color:#000'>abc</div>");
    let before = raster(&t.paint(), W, H);
    t.click(15, 2);
    let after = raster(&t.paint(), W, H);
    let mut changed = vec![255; before.len()];
    for (k, (a, b)) in before.chunks(4).zip(after.chunks(4)).enumerate() {
        if a != b {
            changed[4 * k..4 * k + 3].fill(0);
        }
    }
    let (x0, y0, x1, y1) = ink(&changed);
    assert!(x1 > x0 + 10 && y1 == y0 + 1 && y0 <= 1, "{:?}", (x0, y0, x1, y1));
}

#[test]
fn an_orthogonal_box_takes_its_size_from_its_content_and_its_insets() {
    // Un texto horizontal dentro de una caja vertical de ancho fijo: parte en lineas a ese ancho.
    let mut t = page(
        "<div class=v style='width:120px'><div id=h style='writing-mode:horizontal-tb'>uno dos tres cuatro cinco seis</div></div>
         <div id=cb style='position:relative;width:320px;height:100px'><span id=abs class=v style='position:absolute;left:60px;right:40px;height:20px'></span></div>
         <div style='float:left'><div id=pct class=v style='display:flex;padding:1000%'></div></div>",
    );
    let got = t.js("r('h') + '|' + r('abs') + '|' + r('pct')");
    let v: Vec<Vec<f32>> = got.split('|').map(|r| r.split(' ').map(|n| n.parse().unwrap()).collect()).collect();
    assert!(v[0][2] == 120.0 && v[0][3] >= 90.0, "{got}");
    // Con los dos lados y el ancho automatico, ocupa lo que queda entre ellos.
    assert_eq!((v[1][0], v[1][2], v[1][3]), (60.0, 220.0, 20.0), "{got}");
    assert_eq!((v[2][2], v[2][3]), (0.0, 0.0), "{got}");
}

#[test]
fn boxes_on_a_mixed_vertical_line_are_centred_on_it() {
    let box_ = "<span id=b style='display:inline-block;width:50px;height:50px'></span>";
    let mut t = page(&format!("<div id=v class=v style='height:80px;width:max-content'>{box_}</div>"));
    assert_eq!(rects(&mut t, &["v", "b"]), ["0 0 50 80", "0 0 50 50"]);
    // Con `sideways-rl` se apoya en la linea base alfabetica y queda hueco para los descendentes.
    t.js("$('v').style.writingMode = 'sideways-rl'");
    t.tick(16);
    let width: f32 = t.js("$('v').getBoundingClientRect().width").parse().unwrap();
    assert!(width > 51.0, "{width}");
}

#[test]
fn a_stretched_orthogonal_flex_item_and_percentages_of_an_automatic_block() {
    let span = "<span style='display:inline-block;inline-size:100px;block-size:50px'></span>";
    let mut t = page(&format!(
        "<div style='display:flex;height:100px;width:max-content;line-height:0'><div id=v class=v>{span}{span}</div></div>\
         <div style='display:inline-grid;width:10px;height:10px;grid:1px auto 2px / 3px auto 4px;place-items:start'>\
         <div id=i class=v style='grid-area:2/2;height:100%;width:100%'><div id=c style='width:30px;height:30px'></div></div></div>"
    ));
    // El elemento estirado a 100 de alto parte en dos columnas y mide lo que las dos.
    assert_eq!(rects(&mut t, &["v"]), ["0 0 100 100"]);
    // En una pista automatica el alto en porcentaje es el del contenido, no el de la ventana.
    assert_eq!(t.js("$('i').getBoundingClientRect().height"), "30");
}

#[test]
fn a_subgrid_or_an_auto_filled_grid_across_the_turn_stays_horizontal() {
    for (outer, grid) in [("", "grid-template:subgrid / subgrid"), ("", "grid-template-columns:repeat(auto-fill, 50px)")] {
        let mut t = page(&format!(
            "<div style='display:grid;justify-items:start;{outer}'><div id=g style='display:grid;writing-mode:vertical-rl;{grid}'><div id=a style='width:40px;height:10px'></div></div></div>"
        ));
        assert_eq!(rects(&mut t, &["a"]), ["0 0 40 10"], "{grid}");
        assert_eq!(t.js("getComputedStyle($('g')).writingMode"), "vertical-rl");
        assert!(t.js("$('g').getBoundingClientRect().width").parse::<f32>().unwrap() >= 40.0);
    }
}

#[test]
fn a_box_without_text_in_a_vertical_flex_line_is_centred_like_on_a_text_line() {
    let mut t = page(
        "<div class=v style='width:100px;height:100px;line-height:0'><span id=a style='display:inline-block;width:100px;height:50px'></span>\
         <span style='display:inline-flex'><div id=b style='width:100px;height:50px'></div></span></div>",
    );
    assert_eq!(rects(&mut t, &["a", "b"]), ["0 0 100 50", "0 50 100 50"]);
}
