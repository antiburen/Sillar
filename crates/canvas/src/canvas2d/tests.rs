//! Lienzos enteros al azar, dibujados a la vez por el camino de ahora y por el de antes de
//! `mix` (la composicion en coma flotante y sin copia directa): los pixeles tienen que salir
//! iguales despues de cada orden.

use super::*;
use sillar_text::db::{DirSource, FontDb};

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
    fn int(&mut self, from: i32, to: i32) -> f32 {
        (from + self.below((to - from + 1) as u64) as i32) as f32
    }
    /// Casi siempre entero, para que el dibujo caiga en pixeles.
    fn coordinate(&mut self, from: i32, to: i32) -> f32 {
        let v = self.int(from, to);
        if self.one_in(5) { v + self.below(8) as f32 / 8.0 } else { v }
    }
    fn colour(&mut self) -> [u8; 4] {
        let a = match self.below(3) {
            0 => 255,
            _ => self.below(256) as u8,
        };
        [self.below(256) as u8, self.below(256) as u8, self.below(256) as u8, a]
    }
}

/// Imagen BGRA premultiplicada con zonas opacas, transparentes y translucidas.
fn bitmap(rng: &mut Rng, w: u32, h: u32) -> w::Bitmap {
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let a = match (x / 7 + y / 5) % 3 {
                0 => 255,
                1 => 0,
                _ => rng.below(256) as u32,
            };
            data.extend([0, 1, 2].map(|_| (rng.below(256) as u32 * a / 255) as u8));
            data.push(a as u8);
        }
    }
    w::Bitmap { width: w, height: h, data: data.into() }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> w::CanvasPath {
    use w::PathVerb as V;
    w::CanvasPath { verbs: vec![V::Move, V::Line, V::Line, V::Line, V::Close], points: vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]] }
}

fn any_rect(rng: &mut Rng) -> w::CanvasPath {
    let (x, y) = (rng.coordinate(-8, 40), rng.coordinate(-8, 32));
    rect(x, y, rng.coordinate(1, 48), rng.coordinate(1, 40))
}

fn state(rng: &mut Rng) -> w::DrawState {
    let (e, f) = (rng.coordinate(-6, 6) as f64, rng.coordinate(-6, 6) as f64);
    let transform = match rng.below(10) {
        0..5 => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        5..8 => [1.0, 0.0, 0.0, 1.0, e, f],
        8 => [1.5, 0.0, 0.0, 0.75, e, f],
        _ => [0.8, 0.6, -0.6, 0.8, e, f],
    };
    let clip = match rng.below(8) {
        0 => Some(Arc::new(vec![(any_rect(rng), false)])),
        1 => Some(Arc::new(vec![(rect(3.0, 2.0, 30.0, 28.0), false), (rect(9.5, 4.25, 30.0, 20.5), true)])),
        _ => None,
    };
    w::DrawState {
        transform,
        alpha: match rng.below(8) {
            0 => rng.below(1000) as f32 / 1000.0,
            1 => 0.5,
            _ => 1.0,
        },
        op: if rng.one_in(2) { w::CompositeOp::SourceOver } else { w::CompositeOp::NAMES[rng.below(26) as usize].1 },
        shadow: rng.one_in(10).then(|| w::Shadow { color: rng.colour(), blur: rng.int(0, 6), dx: rng.coordinate(-9, 9), dy: rng.coordinate(-9, 9) }),
        filters: if rng.one_in(12) { vec![w::CanvasFilter::Blur(1.5), w::CanvasFilter::Brightness(1.3)] } else { Vec::new() },
        smoothing: !rng.one_in(4),
        quality: rng.below(3) as u8,
        clip,
    }
}

fn canvas(kit: &Arc<CanvasKit>, width: u32, height: u32, old_way: bool) -> GfxCanvas {
    let mut c = GfxCanvas::new(kit.clone());
    c.old_way = old_way;
    assert!(w::CanvasBackend::resize(&mut c, width, height));
    c
}

#[test]
fn whole_canvases_are_the_same_as_without_the_integer_mixing_and_the_direct_copy() {
    use w::CanvasBackend;
    let kit = CanvasKit::new(Arc::new(FontDb::new(Vec::new(), Arc::new(DirSource::new(std::path::Path::new("no-fonts"))), 1 << 16)));
    let (width, height) = (48, 40);
    let mut direct = 0;
    for seed in 0..600 {
        let mut rng = Rng(0x2545_F491_4F6C_DD1D + seed * 2);
        let images = [bitmap(&mut rng, 24, 20), bitmap(&mut rng, 64, 48), bitmap(&mut rng, 5, 7)];
        let (mut new, mut old) = (canvas(&kit, width, height, false), canvas(&kit, width, height, true));
        let background: Vec<u8> = (0..width * height).flat_map(|_| rng.colour()).collect();
        for c in [&mut new, &mut old] {
            c.write(0, 0, width, height, &background);
        }
        for step in 0..12 {
            let st = state(&mut rng);
            let image = &images[rng.below(3) as usize];
            let (iw, ih) = (image.width as i32, image.height as i32);
            let src = if rng.one_in(2) {
                [0.0, 0.0, iw as f32, ih as f32]
            } else {
                let (x, y) = (rng.coordinate(0, iw - 2), rng.coordinate(0, ih - 2));
                [x, y, rng.coordinate(1, iw - x as i32), rng.coordinate(1, ih - y as i32)]
            };
            let mut dst = [rng.coordinate(-20, 44), rng.coordinate(-20, 36), src[2], src[3]];
            if rng.one_in(4) {
                (dst[2], dst[3]) = (rng.coordinate(1, 60), rng.coordinate(1, 50));
            }
            let paint = w::CanvasPaint::Color(rng.colour());
            let path = any_rect(&mut rng);
            let kind = rng.below(8);
            for c in [&mut new, &mut old] {
                let op = match kind {
                    0 => w::DrawOp::Fill { path: &path, even_odd: false, paint: &paint },
                    1 => w::DrawOp::Clear { path: &path },
                    _ => w::DrawOp::Image { image, src, dst },
                };
                c.draw(&st, op);
            }
            if kind >= 2 && st.shadow.is_none() && st.filters.is_empty() && !unbounded(st.op) {
                direct += usize::from(copy_1_to_1(&matrix(&st.transform), src, dst, &image_of(image).unwrap()).is_some());
            }
            assert!(
                new.image.as_ref().map(|i| &i.data) == old.image.as_ref().map(|i| &i.data),
                "seed {seed} step {step}: {st:?} kind {kind} src {src:?} dst {dst:?}"
            );
        }
    }
    // Que la copia directa se haya probado de verdad.
    assert!(direct > 1000, "{direct}");
}

/// Pintar por baldosas los rellenos, trazos e imagenes da los mismos pixeles que pintar una capa del
/// tamano de su caja, con lienzos de muchas baldosas y trazos que cruzan unas y no otras.
#[test]
fn painting_tile_by_tile_gives_the_same_pixels_as_one_layer() {
    use w::CanvasBackend;
    use w::PathVerb as V;
    let kit = CanvasKit::new(Arc::new(FontDb::new(Vec::new(), Arc::new(DirSource::new(std::path::Path::new("no-fonts"))), 1 << 16)));
    let (width, height) = (700u32, 150u32);
    let pattern = bitmap(&mut Rng(99), 9, 7);
    let picture = bitmap(&mut Rng(7), 67, 41);
    for seed in 0..120 {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 + seed * 2);
        let (mut new, mut old) = (canvas(&kit, width, height, false), canvas(&kit, width, height, true));
        for step in 0..6 {
            let mut st = state(&mut rng);
            if rng.one_in(2) {
                st.op = w::CompositeOp::SourceOver;
                st.filters = Vec::new();
            }
            let mut path = w::CanvasPath { verbs: Vec::new(), points: Vec::new() };
            let point = |rng: &mut Rng| [rng.coordinate(-60, 760), rng.coordinate(-40, 190)];
            for _ in 0..1 + rng.below(3) {
                path.verbs.push(V::Move);
                path.points.push(point(&mut rng));
                for _ in 0..1 + rng.below(5) {
                    let (verb, n) = [(V::Line, 1), (V::Line, 1), (V::Quad, 2), (V::Cubic, 3)][rng.below(4) as usize];
                    path.verbs.push(verb);
                    for _ in 0..n {
                        path.points.push(point(&mut rng));
                    }
                }
                if rng.one_in(3) {
                    path.verbs.push(V::Close);
                }
            }
            let paint = match rng.below(6) {
                0 => w::CanvasPaint::Gradient(Arc::new(w::GradientSpec {
                    shape: w::GradientShape::Linear { x0: 10.0, y0: 5.0, x1: 600.0, y1: 120.0 },
                    stops: vec![(0.0, rng.colour()), (0.4, rng.colour()), (1.0, rng.colour())],
                })),
                1 => w::CanvasPaint::Pattern(Arc::new(w::PatternSpec {
                    image: pattern.clone(),
                    repeat_x: true,
                    repeat_y: true,
                    transform: [1.0, 0.0, 0.0, 1.0, 2.5, 1.0],
                })),
                _ => w::CanvasPaint::Color(rng.colour()),
            };
            let style = w::StrokeStyle {
                width: [1.0, 2.0, 0.4, 9.0, 40.0][rng.below(5) as usize],
                cap: rng.below(3) as u8,
                join: rng.below(3) as u8,
                miter_limit: 10.0,
                dashes: if rng.one_in(5) { vec![7.0, 4.0] } else { Vec::new() },
                dash_offset: 1.5,
            };
            let kind = rng.below(5);
            // A veces un rectangulo, casi siempre sobre pixeles enteros, y a veces se borra.
            if rng.one_in(3) {
                path = any_rect(&mut rng);
                // Y con lados en cualquier sitio, tambien mas estrechos que un pixel.
                if rng.one_in(3) {
                    let mut at = |from: i32, to: i32| rng.int(from * 100, to * 100) / 100.0;
                    path = rect(at(-20, 690), at(-20, 140), at(0, 90), at(0, 40));
                }
            }
            let clear = rng.one_in(12);
            // Escalas y volteos que no redondean, tambien por el atajo de los rectangulos.
            if rng.one_in(4) {
                let (a, d) = [(2.0, 2.0), (-1.0, 1.0), (4.0, -2.0), (1.0, -1.0)][rng.below(4) as usize];
                st.transform = [a, 0.0, 0.0, d, f64::from(rng.coordinate(-6, 6)), f64::from(rng.coordinate(-6, 6))];
            }
            // Imagenes escaladas: enteras o a trozos, hacia atras y mas alla de varias baldosas.
            let src = match rng.below(3) {
                0 => [0.0, 0.0, 67.0, 41.0],
                1 => [rng.coordinate(0, 30), rng.coordinate(0, 20), rng.coordinate(1, 30), rng.coordinate(1, 20)],
                _ => [3.0, 4.0, 2.0, 3.0],
            };
            let size = |rng: &mut Rng| {
                if rng.one_in(6) { -rng.coordinate(1, 300) } else { rng.coordinate(1, 600) }
            };
            let dst = [rng.coordinate(-80, 700), rng.coordinate(-30, 140), size(&mut rng), size(&mut rng) / 3.0];
            for c in [&mut new, &mut old] {
                let op = match kind {
                    _ if clear => w::DrawOp::Clear { path: &path },
                    3.. => w::DrawOp::Image { image: &picture, src, dst },
                    0 => w::DrawOp::Fill { path: &path, even_odd: step % 2 == 0, paint: &paint },
                    _ => w::DrawOp::Stroke { path: &path, style: &style, paint: &paint },
                };
                c.draw(&st, op);
            }
            assert!(new.image.as_ref().map(|i| &i.data) == old.image.as_ref().map(|i| &i.data), "seed {seed} step {step}: {st:?} kind {kind} {style:?}");
        }
    }
}

/// `putImageData`: recorta al lienzo, premultiplica y no lee mas de lo que le dan.
#[test]
fn write_clips_and_premultiplies() {
    let want = |p: &[u8]| {
        let m = |c: u8| ((u32::from(c) * u32::from(p[3]) + 127) / 255) as u8;
        [m(p[2]), m(p[1]), m(p[0]), p[3]]
    };
    use w::CanvasBackend;
    let kit = CanvasKit::new(Arc::new(FontDb::new(Vec::new(), Arc::new(DirSource::new(std::path::Path::new("no-fonts"))), 1 << 16)));
    let (cw, ch) = (40u32, 3u32);
    // 50 x 5 pixeles, con bloques opacos y sin serlo.
    let rgba: Vec<u8> = (0..50 * 5).flat_map(|i: u32| [i as u8, (i * 7) as u8, (i * 13) as u8, if i < 90 { 255 } else { (i * 3) as u8 }]).collect();
    for (x, y, w, h, len) in [
        (0, 0, 40, 3, 480),
        (-3, -1, 50, 5, 1000),
        (5, 1, 7, 1, 28),
        (38, 2, 5, 5, 100),
        (40, 0, 4, 4, 64),
        (-9, 0, 4, 4, 64),
        (2, 0, 30, 3, 250),
        (0, 0, 4, 3, 0),
    ] {
        let mut c = canvas(&kit, cw, ch, false);
        c.write(x, y, w, h, &rgba[..len]);
        let got = c.snapshot().expect("con memoria");
        for (i, q) in got.data.as_chunks::<4>().0.iter().enumerate() {
            let (col, row) = (i64::from(i as u32 % cw) - i64::from(x), i64::from(i as u32 / cw) - i64::from(y));
            let s = (row * i64::from(w) + col) * 4;
            let inside = (0..i64::from(w)).contains(&col) && (0..i64::from(h)).contains(&row) && s + 4 <= len as i64;
            let expected = if inside { want(&rgba[s as usize..]) } else { [0; 4] };
            assert_eq!(*q, expected, "{x} {y} {w} {h} {len} pixel {i}");
        }
    }
}

/// Las marcas quedan donde las pone el compositor de texto, se pinte con un color, con un
/// degradado (por contornos) o se mida: `measureText` abarca lo pintado.
#[test]
fn marks_are_painted_where_they_are_measured() {
    use w::CanvasBackend;
    let kit = CanvasKit::new(Arc::new(FontDb::system(64 << 20)));
    let (width, height) = (200u32, 120u32);
    let font = w::FontSpec {
        families: vec!["sans-serif".into()],
        size: 40.0,
        weight: 400.0,
        italic: false,
        oblique: false,
        stretch: 100.0,
        caps: "normal".into(),
        letter_spacing: 0.0,
        word_spacing: 0.0,
        lang: None,
    };
    let black = [0, 0, 0, 255];
    let colour = w::CanvasPaint::Color(black);
    let gradient = w::CanvasPaint::Gradient(Arc::new(w::GradientSpec {
        shape: w::GradientShape::Linear { x0: 0.0, y0: 0.0, x1: 200.0, y1: 0.0 },
        stops: vec![(0.0, black), (1.0, black)],
    }));
    let st = state(&mut Rng(1));
    let st = w::DrawState {
        transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        alpha: 1.0,
        op: w::CompositeOp::SourceOver,
        shadow: None,
        filters: Vec::new(),
        clip: None,
        ..st
    };
    let (x, y) = (30.0, 70.0);
    // Tonos sobre vocales del tailandes y diacriticos apilados.
    for text in ["\u{e17}\u{e35}\u{e48}\u{e1b}\u{e39}\u{e49}", "q\u{302}\u{302}j\u{323}", "Ab"] {
        for paint in [&colour, &gradient] {
            let mut c = canvas(&kit, width, height, false);
            c.draw(
                &st,
                w::DrawOp::Text {
                    text,
                    font: &font,
                    x,
                    y,
                    max_width: None,
                    anchor: w::TextAnchor::Left,
                    baseline: w::TextBaseline::Alphabetic,
                    rtl: false,
                    paint,
                    stroke: None,
                },
            );
            let m = c.measure_text(text, &font);
            let data = &c.image.as_ref().unwrap().data;
            let painted: Vec<u32> = (0..height).filter(|row| (0..width).any(|col| data[((row * width + col) * 4 + 3) as usize] > 128)).collect();
            let (Some(&top), Some(&bottom)) = (painted.first(), painted.last()) else {
                continue;
            };
            let (wanted_top, wanted_bottom) = (y - m.actual_ascent, y + m.actual_descent);
            assert!(
                (top as f32 - wanted_top).abs() <= 2.0 && (bottom as f32 + 1.0 - wanted_bottom).abs() <= 2.0,
                "{text:?}: pintado de {top} a {bottom}, medido de {wanted_top} a {wanted_bottom}"
            );
        }
    }
}

/// El texto compuesto una vez y con la caja sacada de las cajas guardadas de sus glifos da los
/// mismos pixeles que compuesto de nuevo y con la caja de sus contornos; y con un color y derecho,
/// los mismos que con todo el lienzo como caja (salvo un nivel, por el redondeo de la posicion
/// desde el origen de la capa): nada se queda fuera, ni la inclinada ni la negrita
/// simuladas, ni las marcas que se salen de su avance, ni los emojis. Cada orden se repite, ya con
/// lo guardado.
#[test]
fn text_with_what_is_kept_paints_the_same() {
    use w::CanvasBackend;
    let kit = CanvasKit::new(Arc::new(FontDb::system(64 << 20)));
    let (width, height) = (240u32, 110u32);
    let texts = [
        "fj\u{ff} Tf.",
        "q\u{302}\u{302} Z\u{303}\u{30a} j\u{323}",
        "\u{e01}\u{e49}\u{e17}\u{e35}\u{e48}\u{e1b}\u{e39}\u{e49}",
        "a \u{1f600}\u{1f44d}\u{1f3fd} b",
        "\u{5e9}\u{5c1}\u{5b8} \u{645}\u{650}\u{62b}",
        "\u{6f22}\u{5b57} AV W",
        "   ",
        "\u{2500}\u{2588}\u{222b}",
    ];
    let families = ["sans-serif", "serif", "Arial", "MS Gothic", "Segoe UI Emoji", "Segoe UI Symbol"];
    let mut rng = Rng(0x5EED_7E47);
    let fresh = |old_way, whole| {
        let mut c = canvas(&kit, width, height, old_way);
        c.whole_text_box = whole;
        c
    };
    let (mut new, mut old, mut whole) = (fresh(false, false), fresh(true, false), fresh(false, true));
    for round in 0..600 {
        if round % 3 == 0 {
            (new, old, whole) = (fresh(false, false), fresh(true, false), fresh(false, true));
        }
        let mut st = state(&mut rng);
        if !rng.one_in(3) {
            st.op = w::CompositeOp::SourceOver;
            st.filters = Vec::new();
        }
        let font = w::FontSpec {
            families: vec![families[rng.below(families.len() as u64) as usize].into()],
            size: [7.0, 10.0, 13.5, 16.0, 29.0, 44.0][rng.below(6) as usize],
            weight: if rng.one_in(3) { 700.0 } else { 400.0 },
            italic: rng.one_in(3),
            oblique: false,
            stretch: 100.0,
            caps: "normal".into(),
            letter_spacing: if rng.one_in(6) { 3.0 } else { 0.0 },
            word_spacing: 0.0,
            lang: None,
        };
        let text = texts[rng.below(texts.len() as u64) as usize];
        let paint = match rng.below(6) {
            0 => w::CanvasPaint::Gradient(Arc::new(w::GradientSpec {
                shape: w::GradientShape::Linear { x0: 0.0, y0: 0.0, x1: 240.0, y1: 90.0 },
                stops: vec![(0.0, rng.colour()), (1.0, rng.colour())],
            })),
            _ => w::CanvasPaint::Color(rng.colour()),
        };
        let stroke = rng.one_in(5).then(|| w::StrokeStyle {
            width: [1.0, 3.0][rng.below(2) as usize],
            cap: 0,
            join: 1,
            miter_limit: 4.0,
            dashes: Vec::new(),
            dash_offset: 0.0,
        });
        let (x, y) = (rng.coordinate(-20, 200), rng.coordinate(-10, 120));
        let max_width = rng.one_in(8).then_some(60.0);
        let anchor = [w::TextAnchor::Left, w::TextAnchor::Center, w::TextAnchor::Right][rng.below(3) as usize];
        let baseline = [w::TextBaseline::Alphabetic, w::TextBaseline::Top, w::TextBaseline::Bottom][rng.below(3) as usize];
        // Con un color, sin girar y sin sombra no hay contorno ni capa que dependan de la caja.
        let upright = matches!(paint, w::CanvasPaint::Color(_))
            && stroke.is_none()
            && st.shadow.is_none()
            && st.transform[1] == 0.0
            && st.transform[0] == st.transform[3];
        // Con glifos de color la caja es la de sus mapas de bits, no la de sus contornos.
        let emoji = text.contains('\u{1f600}');
        for again in 0..2 {
            for c in [&mut new, &mut old, &mut whole] {
                c.draw(&st, w::DrawOp::Text { text, font: &font, x, y, max_width, anchor, baseline, rtl: false, paint: &paint, stroke: stroke.as_ref() });
            }
            let pixels = |c: &GfxCanvas| c.image.as_ref().map(|i| i.data.clone());
            let what = || format!("ronda {round}.{again}: {text:?} {font:?} en ({x}, {y}) {st:?} trazo {stroke:?}");
            if !emoji {
                assert!(pixels(&new) == pixels(&old), "{}", what());
            }
            if upright {
                let (a, b) = (pixels(&new).unwrap(), pixels(&whole).unwrap());
                let worst = a.iter().zip(b.iter()).map(|(x, y)| x.abs_diff(*y)).max();
                assert!(worst <= Some(1), "recortado ({worst:?}), {}", what());
            }
            // Para la orden siguiente los tres parten de lo mismo.
            (old.image, whole.image) = (new.image.clone(), new.image.clone());
        }
    }
}

#[test]
fn what_is_kept_of_the_text_has_a_bound() {
    use w::CanvasBackend;
    let kit = CanvasKit::new(Arc::new(FontDb::system(64 << 20)));
    let mut c = canvas(&kit, 50, 20, false);
    let font = w::FontSpec {
        families: vec!["sans-serif".into()],
        size: 12.0,
        weight: 400.0,
        italic: false,
        oblique: false,
        stretch: 100.0,
        caps: "normal".into(),
        letter_spacing: 0.0,
        word_spacing: 0.0,
        lang: None,
    };
    for i in 0..3000 {
        c.measure_text(&format!("linea numero {i}"), &font);
    }
    // Una larga no se guarda.
    c.measure_text(&"x".repeat(1000), &font);
    let (lines, glyphs) = kit.current_fonts().kept();
    assert!(lines > 0 && lines <= textcache::MAX_LINES && glyphs <= textcache::MAX_GLYPHS, "{lines} {glyphs}");
    // Lo compuesto con un espaciado no vale para otro.
    let wide = w::FontSpec { letter_spacing: 5.0, ..font.clone() };
    assert!(c.measure_text("abc", &wide).width > c.measure_text("abc", &font).width + 10.0);
    // Al cambiar las fuentes no queda nada.
    kit.set_fonts(Arc::new(FontDb::system(64 << 20)));
    assert_eq!(kit.current_fonts().kept(), (0, 0));
}
