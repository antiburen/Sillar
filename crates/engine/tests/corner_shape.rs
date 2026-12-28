//! `corner-shape`: fondo, borde, contorno, sombras, recortes y pruebas de impacto siguen la forma.
#![forbid(unsafe_code)]

mod common;
use common::*;

const WHITE: (u8, u8, u8) = (255, 255, 255);
const RED: (u8, u8, u8) = (255, 0, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);
const GREEN: (u8, u8, u8) = (0, 128, 0);
const BLACK: (u8, u8, u8) = (0, 0, 0);

/// Las formas y a que distancia de la esquina, en x y en y, cruza cada una la diagonal con un radio
/// de 40.
const SHAPES: [(&str, i32); 6] = [("square", 0), ("squircle", 6), ("round", 12), ("bevel", 20), ("scoop", 28), ("notch", 40)];

fn shot(html: &str) -> Vec<u8> {
    let mut t = Test::sized(300, 200, 1.0);
    t.load(&format!("<!DOCTYPE html><body style='margin:0;background:white'>{html}"));
    let list = t.paint();
    raster(&list, 300, 200)
}

#[track_caller]
fn at(p: &[u8], x: i32, y: i32, expected: (u8, u8, u8)) {
    let got = pixel(p, 300, x as u32, y as u32);
    let near = got.0.abs_diff(expected.0) <= 6 && got.1.abs_diff(expected.1) <= 6 && got.2.abs_diff(expected.2) <= 6;
    assert!(near, "({x}, {y}) = {got:?}, se esperaba {expected:?}");
}

/// En la diagonal de las cuatro esquinas de la caja `(x, y, w, h)`, `outside` antes de `d` e
/// `inside` despues.
#[track_caller]
fn diagonals(p: &[u8], (x, y, w, h): (i32, i32, i32, i32), d: i32, outside: (u8, u8, u8), inside: (u8, u8, u8)) {
    for (cx, cy, sx, sy) in [(x, y, 1, 1), (x + w - 1, y, -1, 1), (x + w - 1, y + h - 1, -1, -1), (x, y + h - 1, 1, -1)] {
        if d >= 3 {
            at(p, cx + sx * (d - 3), cy + sy * (d - 3), outside);
        }
        at(p, cx + sx * (d + 2), cy + sy * (d + 2), inside);
    }
}

#[test]
fn backgrounds_follow_each_shape() {
    for (shape, d) in SHAPES {
        let p = shot(&format!("<div style='margin:10px;width:100px;height:100px;background:red;border-radius:40px;corner-shape:{shape}'></div>"));
        diagonals(&p, (10, 10, 100, 100), d, WHITE, RED);
        at(&p, 60, 10, RED);
        at(&p, 10, 60, RED);
        at(&p, 60, 8, WHITE);
    }
}

#[test]
fn each_corner_has_its_own_shape() {
    let p = shot("<div style='margin:10px;width:100px;height:100px;background:red;border-radius:40px;corner-shape:notch square bevel scoop'></div>");
    at(&p, 40, 40, WHITE);
    at(&p, 108, 11, RED);
    at(&p, 92, 92, WHITE);
    at(&p, 85, 85, RED);
    at(&p, 30, 90, WHITE);
    at(&p, 40, 80, RED);
}

#[test]
fn background_clip_uses_the_inner_contour() {
    let p = shot(
        "<div style='margin:10px;width:80px;height:80px;padding:10px;background:red;background-clip:content-box;\
         border-radius:30px;corner-shape:notch'></div>",
    );
    // La caja de borde es de 100x100 y la de contenido empieza en 20. Su contorno va 10 por
    // dentro del exterior: la muesca llega hasta 50.
    at(&p, 45, 45, WHITE);
    at(&p, 55, 55, RED);
    at(&p, 55, 22, RED);
    at(&p, 45, 22, WHITE);
}

#[test]
fn borders_lie_between_the_outer_and_inner_contours() {
    for shape in ["bevel", "scoop", "notch", "squircle"] {
        let p = shot(&format!(
            "<div style='margin:10px;width:80px;height:80px;border:10px solid blue;background:red;border-radius:30px;corner-shape:{shape}'></div>"
        ));
        at(&p, 60, 15, BLUE);
        at(&p, 15, 60, BLUE);
        at(&p, 105, 60, BLUE);
        at(&p, 60, 105, BLUE);
        at(&p, 60, 60, RED);
        at(&p, 11, 11, WHITE);
    }
    // En un bisel el borde mide lo mismo en la diagonal: de x+y = 40 a 40 + 10 * raiz de 2.
    let p = shot("<div style='margin:10px;width:80px;height:80px;border:10px solid blue;background:red;border-radius:40px;corner-shape:bevel'></div>");
    at(&p, 28, 28, WHITE);
    at(&p, 32, 32, BLUE);
    at(&p, 35, 35, BLUE);
    at(&p, 39, 39, RED);
}

#[test]
fn sides_keep_their_widths_and_colors() {
    let p = shot(
        "<div style='margin:10px;width:70px;height:70px;border-style:solid;border-width:10px 20px 20px 10px;\
         border-color:red green blue black;border-radius:40px;corner-shape:bevel'></div>",
    );
    at(&p, 60, 14, RED);
    at(&p, 100, 60, GREEN);
    at(&p, 60, 100, BLUE);
    at(&p, 14, 60, BLACK);
    at(&p, 60, 60, WHITE);
    at(&p, 13, 13, WHITE);
}

#[test]
fn border_styles_stay_inside_the_shape() {
    for style in ["double", "dotted", "dashed", "groove", "ridge", "inset", "outset"] {
        let p = shot(&format!("<div style='margin:10px;width:76px;height:76px;border:12px {style} #36c;border-radius:40px;corner-shape:scoop'></div>"));
        // Fuera del contorno (dentro del hueco de la esquina) y en el interior no hay nada.
        at(&p, 22, 22, WHITE);
        at(&p, 97, 97, WHITE);
        at(&p, 60, 60, WHITE);
        let painted = (10..110).flat_map(|y| (10..110).map(move |x| (x, y))).filter(|&(x, y)| pixel(&p, 300, x, y) != WHITE).count();
        assert!(painted > 200, "{style}: {painted}");
    }
}

#[test]
fn outlines_follow_the_outer_contour() {
    let p = shot("<div style='margin:20px;width:100px;height:100px;outline:6px solid blue;border-radius:40px;corner-shape:bevel;background:red'></div>");
    at(&p, 70, 16, BLUE);
    at(&p, 16, 70, BLUE);
    // En la esquina el contorno corre por fuera del bisel (x + y = 40 + 40), no del rectangulo.
    at(&p, 38, 38, BLUE);
    at(&p, 18, 18, WHITE);
    at(&p, 43, 43, RED);
}

#[test]
fn outer_and_inner_shadows_take_the_shape() {
    let p = shot("<div style='margin:10px;width:100px;height:100px;box-shadow:150px 0 0 0 black;border-radius:40px;corner-shape:notch;background:red'></div>");
    diagonals(&p, (160, 10, 100, 100), 40, WHITE, BLACK);
    diagonals(&p, (10, 10, 100, 100), 40, WHITE, RED);
    // La de dentro, a partir del borde interior.
    let p =
        shot("<div style='margin:10px;width:100px;height:100px;box-shadow:inset 0 0 0 10px black;border-radius:40px;corner-shape:bevel;background:red'></div>");
    at(&p, 60, 15, BLACK);
    at(&p, 33, 33, BLACK);
    at(&p, 39, 39, RED);
    at(&p, 27, 27, WHITE);
    at(&p, 60, 60, RED);
    // Con desenfoque, a media sombra en el borde recto y nada dentro de la caja.
    let p = shot("<div style='margin:30px;width:100px;height:100px;box-shadow:0 0 10px 0 black;border-radius:40px;corner-shape:bevel'></div>");
    let edge = pixel(&p, 300, 80, 29).0;
    assert!((90..170).contains(&edge), "{edge}");
    at(&p, 80, 80, WHITE);
    at(&p, 80, 31, WHITE);
}

#[test]
fn overflow_clips_to_the_inner_contour() {
    for (shape, d) in SHAPES {
        let p = shot(&format!(
            "<div style='margin:10px;width:100px;height:100px;overflow:hidden;border-radius:40px;corner-shape:{shape}'>\
             <div style='width:300px;height:300px;background:green'></div></div>"
        ));
        diagonals(&p, (10, 10, 100, 100), d, WHITE, GREEN);
    }
}

#[test]
fn images_and_backdrop_filters_are_clipped() {
    let mut t = Test::sized(300, 200, 1.0);
    t.resource("https://example.test/dir/b.png", "image/png", png(100, 100, [0, 0, 255, 255]));
    t.load(
        "<!DOCTYPE html><body style='margin:0;background:white'>\
         <img src=b.png style='position:absolute;left:10px;top:10px;border-radius:40px;corner-shape:notch'>\
         <div style='position:absolute;left:150px;top:10px;width:100px;height:100px;background:blue'></div>\
         <div style='position:absolute;left:150px;top:10px;width:100px;height:100px;backdrop-filter:invert(1);border-radius:40px;corner-shape:notch'></div>",
    );
    let p = raster(&t.paint(), 300, 200);
    diagonals(&p, (10, 10, 100, 100), 40, WHITE, BLUE);
    diagonals(&p, (150, 10, 100, 100), 40, BLUE, (255, 255, 0));
}

#[test]
fn blank_frames_are_clipped() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0;background:white'>\
         <iframe id=f style='position:absolute;left:10px;top:10px;width:100px;height:100px;border:0;border-radius:40px;corner-shape:notch'></iframe>",
    );
    t.js("const d = document.getElementById('f').contentDocument; d.body.style.margin = 0; d.body.innerHTML = '<div style=\"height:200px;background:blue\"></div>'");
    t.tick(20);
    let list = t.paint();
    let (w, h) = (common::W, common::H);
    let p = raster(&list, w, h);
    assert_eq!(pixel(&p, w, 60, 60), BLUE);
    assert_eq!(pixel(&p, w, 25, 25), WHITE);
    assert_eq!(pixel(&p, w, 95, 95), WHITE);
}

#[test]
fn opposite_concave_corners_do_not_overlap() {
    // Con `scoop` y radios del 100% en dos esquinas opuestas, sus curvas se cruzarian y apenas
    // quedaria caja: se reducen (a unos 70px) hasta tocarse.
    let p = shot("<div style='margin:10px;width:100px;height:100px;background:red;border-radius:100% 0;corner-shape:scoop'></div>");
    at(&p, 80, 40, RED);
    at(&p, 40, 80, RED);
    at(&p, 40, 40, WHITE);
    at(&p, 80, 80, WHITE);
}

#[test]
fn the_pointer_respects_the_shape() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body id=b style='margin:0;height:400px'>\
         <div id=d style='position:absolute;left:10px;top:10px;width:100px;height:100px;border-radius:40px;background:red'>\
         <div id=in style='width:100px;height:100px'></div></div>\
         <script>let hits = ''; addEventListener('click', e => hits += e.target.id + ',')</script>",
    );
    let at = |t: &mut Test, x: i32, y: i32| t.js(&format!("document.elementFromPoint({x}, {y}).id"));
    for (shape, d) in SHAPES {
        for clip in ["visible", "hidden"] {
            t.js(&format!("var s = document.getElementById('d').style; s.cornerShape = '{shape}'; s.overflow = '{clip}'"));
            for (x, y, sx, sy) in [(10, 10, 1, 1), (109, 10, -1, 1), (109, 109, -1, -1), (10, 109, 1, -1)] {
                if d >= 3 {
                    let got = at(&mut t, x + sx * (d - 3), y + sy * (d - 3));
                    // Con `overflow: visible` el hijo, que es recto, sigue recibiendo el raton.
                    assert_eq!(got, if clip == "visible" { "in" } else { "b" }, "{shape} {clip} fuera {x} {y}");
                }
                assert_eq!(at(&mut t, x + sx * (d + 2), y + sy * (d + 2)), "in", "{shape} {clip} dentro {x} {y}");
            }
        }
    }
    t.js("document.getElementById('in').remove(); var s = document.getElementById('d').style; s.cornerShape = 'notch'; s.overflow = 'visible'");
    t.click(30, 30).click(60, 60);
    assert_eq!(t.js("hits"), "b,d,");
}

#[test]
fn animations_interpolate_the_shape() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>@keyframes k { from { corner-shape: notch } to { corner-shape: square } }\
         #d { animation: k 2s linear -1s paused }</style><div id=d></div>",
    );
    assert_eq!(t.style("d", "corner-top-left-shape"), "superellipse(0)");
    assert_eq!(
        t.js("const a = document.getElementById('d').animate([{cornerShape: 'round'}, {cornerShape: 'round'}], 1000); getComputedStyle(document.getElementById('d')).cornerShape"),
        "superellipse(1)"
    );
}

#[test]
fn frames_of_other_processes_carry_their_shape() {
    use sillar_engine::compose::Composer;
    let mut t = Test::scripted_composited();
    t.load_pending(
        "<!DOCTYPE html><style>iframe { width: 100px; height: 80px; border: 2px solid; padding: 3px; border-radius: 30px }</style>\
         <iframe src=https://other.test/a style='corner-shape: notch bevel'></iframe><iframe src=https://other.test/b></iframe>",
    );
    t.tick(100);
    let frame = t.page.commit(&mut t.host).and_then(|c| c.frame).expect("fotograma");
    let mut c = Composer::default();
    c.commit(frame, None, std::time::Instant::now());
    let placed = c.frames();
    let shape = placed[0].shape.expect("con forma");
    assert_eq!(shape.insets, [5.0; 4]);
    assert_eq!(shape.corners.k, [f32::NEG_INFINITY, 0.0, f32::NEG_INFINITY, 0.0]);
    assert_eq!(shape.corners.radii[0], (30.0, 30.0));
    // Con esquinas redondas el marco se compone como siempre.
    assert_eq!(placed[1].shape, None);
}

#[test]
fn changing_only_the_shape_repaints() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0;background:white'><div id=d style='width:100px;height:100px;background:red;border-radius:40px'></div>");
    let corner = |t: &mut Test| {
        let list = t.paint();
        pixel(&raster(&list, common::W, common::H), common::W, 16, 16)
    };
    assert_eq!(corner(&mut t), RED);
    for (shape, color) in [("notch", WHITE), ("round", RED), ("bevel", WHITE)] {
        t.js(&format!("document.getElementById('d').style.cornerShape = '{shape}'"));
        assert_eq!(corner(&mut t), color, "{shape}");
    }
}

#[test]
fn absurd_values_neither_panic_nor_hang() {
    let mut html = String::new();
    for radius in ["1e39px", "1e39%", "100% 0", "0.001px", "calc(1px / 0)"] {
        for shape in ["notch", "scoop", "superellipse(1e39)", "superellipse(-1e39)", "superellipse(-0.999999)", "superellipse(19.999)", "superellipse(-19.999)"]
        {
            html += &format!(
                "<div style='position:absolute;left:10px;top:10px;width:100px;height:80px;border:9px dashed red;overflow:hidden;\
                 outline:1e9px solid blue;outline-offset:-1e9px;box-shadow:1e9px 1e9px 1e9px 1e9px, inset 0 0 1e9px -1e9px;\
                 border-radius:{radius};corner-shape:{shape}'></div>"
            );
        }
    }
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html><body>{html}"));
    let list = t.paint();
    raster(&list, common::W, common::H);
    t.js("for (let x = 0; x < 120; x += 7) document.elementFromPoint(x, x)");
}
