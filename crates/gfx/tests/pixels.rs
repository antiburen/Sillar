//! Pixeles esperados en formas basicas, recortes, capas, imagenes, sombras, desplazamiento,
//! codec y mutaciones aleatorias de display lists.
#![forbid(unsafe_code)]

use sillar_gfx::convolve::{Convolution, Edge};
use sillar_gfx::filter::{Drawing, Graph, Input, Porter, Primitive, Step};
use sillar_gfx::lighting::{Light, Lighting};
use sillar_gfx::list::{Gradient, ImageId};
use sillar_gfx::noise::Turbulence;
use sillar_gfx::*;
use std::sync::Arc;

const W: u32 = 64;
const H: u32 = 64;

fn renderer(threads: usize) -> Renderer {
    Renderer::new(RenderOptions { threads, tile_width: 32, tile_height: 16 }, 1 << 20, 1 << 20)
}

fn draw(list: &DisplayList) -> Vec<u8> {
    let mut px = vec![0u8; (W * H * 4) as usize];
    renderer(2).render(list, &mut px, W, H, W as usize * 4, &[]);
    px
}

fn at(px: &[u8], x: u32, y: u32) -> [u8; 4] {
    let o = ((y * W + x) * 4) as usize;
    [px[o], px[o + 1], px[o + 2], px[o + 3]]
}

fn white() -> Builder {
    Builder::new().with_background(Color::WHITE)
}

#[test]
fn rect_aligned_and_fractional() {
    let mut b = white();
    b.rect(Rect::new(10.0, 10.0, 20.0, 20.0), Color::rgb(255, 0, 0));
    b.rect(Rect::new(40.5, 10.0, 10.0, 10.0), Color::rgb(0, 0, 255));
    let px = draw(&b.finish());
    assert_eq!(at(&px, 15, 15), [0, 0, 255, 255]);
    assert_eq!(at(&px, 10, 10), [0, 0, 255, 255]);
    assert_eq!(at(&px, 29, 29), [0, 0, 255, 255]);
    assert_eq!(at(&px, 30, 15), [255, 255, 255, 255]);
    assert_eq!(at(&px, 9, 15), [255, 255, 255, 255]);
    // Borde a medio pixel: mezcla al 50%.
    let p = at(&px, 40, 12);
    assert!((p[0] as i32 - 255).abs() <= 1 && (p[1] as i32 - 128).abs() <= 2 && (p[2] as i32 - 128).abs() <= 2, "{p:?}");
    assert_eq!(at(&px, 45, 12), [255, 0, 0, 255]);
}

#[test]
fn circle_area_and_rounded_corners() {
    let mut b = Builder::new();
    b.fill_path(Path::ellipse(Point::new(32.0, 32.0), 20.0, 20.0), FillRule::NonZero, Color::BLACK);
    let px = draw(&b.finish());
    let area: f32 = px.as_chunks::<4>().0.iter().map(|p| p[3] as f32 / 255.0).sum();
    let expect = std::f32::consts::PI * 400.0;
    assert!((area - expect).abs() / expect < 0.01, "{area} {expect}");
    let mut b = white();
    b.rounded_rect(Rect::new(8.0, 8.0, 48.0, 48.0), Radii::uniform(16.0), Color::BLACK);
    let px = draw(&b.finish());
    assert_eq!(at(&px, 8, 8), [255, 255, 255, 255]);
    assert_eq!(at(&px, 32, 8), [0, 0, 0, 255]);
    assert_eq!(at(&px, 32, 32), [0, 0, 0, 255]);
    let mid = at(&px, 12, 12);
    assert!(mid[0] > 5 && mid[0] < 250, "{mid:?}");
}

#[test]
fn even_odd_hole() {
    let mut p = Path::rect(Rect::new(8.0, 8.0, 48.0, 48.0));
    p.move_to(20.0, 20.0).line_to(44.0, 20.0).line_to(44.0, 44.0).line_to(20.0, 44.0).close();
    let mut b = white();
    b.fill_path(p.clone(), FillRule::EvenOdd, Color::BLACK);
    let px = draw(&b.finish());
    assert_eq!(at(&px, 32, 32), [255, 255, 255, 255]);
    assert_eq!(at(&px, 12, 12), [0, 0, 0, 255]);
    let mut b = white();
    b.fill_path(p, FillRule::NonZero, Color::BLACK);
    assert_eq!(at(&draw(&b.finish()), 32, 32), [0, 0, 0, 255]);
}

#[test]
fn gradients() {
    let mut b = Builder::new();
    b.gradient_rect(
        Rect::new(0.0, 0.0, 64.0, 64.0),
        Gradient::linear(Point::new(0.0, 0.0), Point::new(64.0, 0.0), vec![(0.0, Color::rgb(255, 0, 0)), (1.0, Color::rgb(0, 0, 255))]),
    );
    let px = draw(&b.finish());
    let l = at(&px, 0, 30);
    let r = at(&px, 63, 30);
    let m = at(&px, 32, 30);
    assert!(l[2] > 250 && l[0] < 5, "{l:?}");
    assert!(r[0] > 250 && r[2] < 5, "{r:?}");
    assert!((m[0] as i32 - 128).abs() < 6 && (m[2] as i32 - 128).abs() < 6, "{m:?}");
    let mut b = Builder::new();
    b.gradient_rect(Rect::new(0.0, 0.0, 64.0, 64.0), Gradient::radial(Point::new(32.0, 32.0), 32.0, 32.0, vec![(0.0, Color::WHITE), (1.0, Color::BLACK)]));
    let px = draw(&b.finish());
    assert!(at(&px, 32, 32)[0] > 245);
    assert!(at(&px, 63, 32)[0] < 10);
    let mut b = Builder::new();
    b.gradient_rect(
        Rect::new(0.0, 0.0, 64.0, 64.0),
        Gradient::conic(Point::new(32.0, 32.0), 0.0, vec![(0.0, Color::rgb(255, 0, 0)), (1.0, Color::rgb(0, 0, 255))]),
    );
    let px = draw(&b.finish());
    // Justo a la derecha del centro (90 grados): un cuarto del recorrido.
    let p = at(&px, 60, 32);
    assert!(p[2] > 170 && p[2] < 210, "{p:?}");
}

#[test]
fn clips_layers_and_blend() {
    let mut b = white();
    b.push_clip_rect(Rect::new(0.0, 0.0, 32.0, 64.0));
    b.rect(Rect::new(0.0, 0.0, 64.0, 64.0), Color::BLACK);
    b.pop_clip();
    b.push_clip_rounded_rect(Rect::new(32.0, 0.0, 32.0, 32.0), Radii::uniform(16.0));
    b.rect(Rect::new(0.0, 0.0, 64.0, 64.0), Color::rgb(0, 255, 0));
    b.pop_clip();
    let px = draw(&b.finish());
    assert_eq!(at(&px, 10, 10), [0, 0, 0, 255]);
    assert_eq!(at(&px, 40, 40), [255, 255, 255, 255]);
    assert_eq!(at(&px, 48, 16), [0, 255, 0, 255]);
    assert_eq!(at(&px, 33, 1), [255, 255, 255, 255]);
    // Capa con opacidad 0.5.
    let mut b = white();
    b.push_opacity(0.5);
    b.rect(Rect::new(0.0, 0.0, 64.0, 64.0), Color::BLACK);
    b.rect(Rect::new(0.0, 0.0, 32.0, 64.0), Color::BLACK);
    b.pop_layer();
    let px = draw(&b.finish());
    let p = at(&px, 10, 10);
    assert!((p[0] as i32 - 127).abs() <= 2, "{p:?}");
    // Multiply sobre rojo.
    let mut b = Builder::new().with_background(Color::rgb(255, 0, 0));
    b.push_layer(1.0, BlendMode::Multiply, vec![]);
    b.rect(Rect::new(0.0, 0.0, 64.0, 64.0), Color::rgb(128, 255, 255));
    b.pop_layer();
    let p = at(&draw(&b.finish()), 5, 5);
    assert!(p[2] >= 127 && p[2] <= 129 && p[1] == 0 && p[0] == 0, "{p:?}");
    // Filtro de escala de grises.
    let mut b = white();
    b.push_layer(1.0, BlendMode::Normal, vec![Filter::Grayscale(1.0)]);
    b.rect(Rect::new(0.0, 0.0, 64.0, 64.0), Color::rgb(255, 0, 0));
    b.pop_layer();
    let p = at(&draw(&b.finish()), 5, 5);
    assert!(p[0] == p[1] && p[1] == p[2], "{p:?}");
}

#[test]
fn strokes_and_transforms() {
    let mut b = white();
    b.line(Point::new(4.0, 10.0), Point::new(60.0, 10.0), 2.0, Color::BLACK);
    b.push_transform(Transform::translate(20.0, 30.0));
    b.rect(Rect::new(0.0, 0.0, 4.0, 4.0), Color::rgb(0, 0, 255));
    b.pop_transform();
    let px = draw(&b.finish());
    assert_eq!(at(&px, 30, 9), [0, 0, 0, 255]);
    assert_eq!(at(&px, 30, 10), [0, 0, 0, 255]);
    assert_eq!(at(&px, 30, 11), [255, 255, 255, 255]);
    assert_eq!(at(&px, 21, 31), [255, 0, 0, 255]);
    assert_eq!(at(&px, 19, 31), [255, 255, 255, 255]);
}

#[test]
fn images_scaled() {
    let img = Image::from_rgba(2, 2, &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255]).unwrap();
    let mut b = Builder::new();
    b.draw_image(&img, Rect::new(0.0, 0.0, 32.0, 32.0), ImageQuality::Pixelated);
    b.draw_image(&img, Rect::new(32.0, 32.0, 32.0, 32.0), ImageQuality::High);
    let px = draw(&b.finish());
    assert_eq!(at(&px, 4, 4), [0, 0, 255, 255]);
    assert_eq!(at(&px, 28, 4), [0, 255, 0, 255]);
    assert_eq!(at(&px, 4, 28), [255, 0, 0, 255]);
    // Bilineal: el centro mezcla los cuatro.
    let c = at(&px, 48, 48);
    assert!(c.iter().take(3).all(|&v| v > 80 && v < 180), "{c:?}");
    // Reduccion con mipmaps: un tablero 64x64 reducido a 8x8 queda gris.
    let mut d = Vec::new();
    for y in 0..64 {
        for x in 0..64 {
            let v = if (x + y) % 2 == 0 { 255 } else { 0 };
            d.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let chk = Image::from_rgba(64, 64, &d).unwrap();
    let mut b = Builder::new();
    b.draw_image(&chk, Rect::new(0.0, 0.0, 8.0, 8.0), ImageQuality::High);
    let p = at(&draw(&b.finish()), 4, 4);
    assert!((p[0] as i32 - 128).abs() < 8, "{p:?}");
}

#[test]
fn box_shadow_outset_inset() {
    let mut b = white();
    b.box_shadow(Rect::new(16.0, 16.0, 32.0, 32.0), Radii::uniform(4.0), Point::new(0.0, 0.0), 8.0, 0.0, Color::BLACK, false);
    let px = draw(&b.finish());
    // Bajo la caja no hay sombra (la caja no se pinta).
    assert_eq!(at(&px, 32, 32), [255, 255, 255, 255]);
    let near = at(&px, 14, 32);
    let far = at(&px, 2, 32);
    assert!(near[0] < 200, "{near:?}");
    assert!(far[0] > near[0]);
    let mut b = white();
    b.box_shadow(Rect::new(8.0, 8.0, 48.0, 48.0), Radii::default(), Point::new(0.0, 0.0), 6.0, 0.0, Color::BLACK, true);
    let px = draw(&b.finish());
    assert_eq!(at(&px, 4, 4), [255, 255, 255, 255]);
    assert!(at(&px, 9, 32)[0] < at(&px, 32, 32)[0]);
}

/// Bordes con el interior vacio forman triangulos que llegan hasta la esquina interior (el truco
/// de las flechas con bordes, y la nariz de Acid2); los lados del mismo color no dejan costura.
#[test]
fn border_triangles_and_seamless_same_color_corners() {
    let side = |width: f32, color: Color| BorderSide { width, color, style: BorderStyle::Solid };
    let (yellow, black) = (Color::rgb(255, 255, 0), Color::BLACK);
    let mut b = white();
    // 24x12 sin borde arriba: el de abajo es un triangulo con la punta arriba en el centro.
    b.border(Rect::new(8.0, 8.0, 24.0, 12.0), Radii::default(), [side(0.0, black), side(12.0, yellow), side(12.0, black), side(12.0, yellow)]);
    let px = draw(&b.finish());
    assert_eq!(at(&px, 19, 9), [0, 0, 0, 255], "punta del triangulo");
    assert_eq!(at(&px, 20, 9), [0, 0, 0, 255]);
    assert_eq!(at(&px, 14, 10), [0, 255, 255, 255], "lado izquierdo junto a la punta (BGRA)");
    assert_eq!(at(&px, 25, 10), [0, 255, 255, 255]);
    assert_eq!(at(&px, 10, 19), [0, 0, 0, 255], "base del triangulo");
    // Lados negros de distinto grosor y uno sin borde: la esquina que comparten es negra entera.
    let mut b = white();
    b.border(Rect::new(4.0, 4.0, 40.0, 30.0), Radii::default(), [side(0.0, black), side(12.0, black), side(7.0, black), side(12.0, black)]);
    let px = draw(&b.finish());
    for i in 0..7 {
        assert_eq!(at(&px, 43 - i, 33 - i), [0, 0, 0, 255], "diagonal de la esquina, paso {i}");
    }
}

/// Regresion (flechas de los menus de Amazon y Stack Overflow): con los lados de los costados
/// transparentes, el unico lado visible sigue siendo un triangulo y no el rectangulo entero.
#[test]
fn border_arrow_with_transparent_sides_stays_a_triangle() {
    let side = |width: f32, color: Color| BorderSide { width, color, style: BorderStyle::Solid };
    let (clear, red) = (Color::rgba(0, 0, 0, 0), Color::rgb(255, 0, 0));
    let mut b = white();
    // `width: 0; height: 0; border-width: 20px 20px 0; border-color: red transparent transparent`.
    b.border(Rect::new(10.0, 10.0, 40.0, 20.0), Radii::default(), [side(20.0, red), side(20.0, clear), side(0.0, clear), side(20.0, clear)]);
    let px = draw(&b.finish());
    assert_eq!(at(&px, 30, 11), [0, 0, 255, 255], "base del triangulo (BGRA)");
    assert_eq!(at(&px, 30, 27), [0, 0, 255, 255], "cerca de la punta");
    assert_eq!(at(&px, 12, 27), [255, 255, 255, 255], "fuera del triangulo, abajo a la izquierda");
    assert_eq!(at(&px, 47, 27), [255, 255, 255, 255], "fuera del triangulo, abajo a la derecha");
}

fn small_drawing() -> DisplayList {
    let mut b = Builder::new();
    b.rect(Rect::new(4.0, 4.0, 8.0, 8.0), Color::rgb(0, 90, 200));
    b.finish()
}

/// Una lista con un filtro que es un solo paso sobre toda la superficie, con `inside` debajo.
fn filtered(primitive: Primitive, inside: impl FnOnce(&mut Builder)) -> DisplayList {
    let region = Rect::new(0.0, 0.0, W as f32, H as f32);
    let mut b = white();
    b.push_filter(Arc::new(Graph { region, steps: vec![Step { primitive, area: region, linear: false }], private_source: false }));
    inside(&mut b);
    b.pop_layer();
    b.finish()
}

fn drawing(list: DisplayList, private: bool) -> Primitive {
    Primitive::Drawing(Drawing { list: Arc::new(list), transform: Transform::IDENTITY, private })
}

#[test]
fn what_a_filter_brings_stays_private_in_the_layers_around_it() {
    // El mapa del de fuera es lo pintado, que mueve 8 a la izquierda lo que tenga rojo.
    let shift = || Primitive::Displace { input: Input::Source, map: Input::Source, by: [16.0, 0.0, 0.0, 0.0], channels: (0, 1) };
    let mut red = Builder::new();
    red.rect(Rect::new(20.0, 20.0, 10.0, 10.0), Color::rgb(255, 0, 0));
    let red = red.finish();
    let outer = |private: bool| {
        draw(&filtered(shift(), |b| {
            let region = Rect::new(0.0, 0.0, W as f32, H as f32);
            let step = Step { primitive: drawing(red.clone(), private), area: region, linear: false };
            b.push_filter(Arc::new(Graph { region, steps: vec![step], private_source: false }));
            b.pop_layer();
        }))
    };
    let (red_here, white) = ([0, 0, 255, 255], [255, 255, 255, 255]);
    let (moved, still) = (outer(false), outer(true));
    assert_eq!((at(&moved, 34, 25), at(&moved, 25, 25)), (red_here, white), "se mueve");
    assert_eq!((at(&still, 34, 25), at(&still, 25, 25)), (white, red_here), "no se mueve");
}

#[test]
fn hostile_filter_drawings_and_tiles() {
    let read = |list: &DisplayList| codec::decode(&codec::encode(list), &|_| None);
    // Un dibujo dentro de otro es el maximo.
    let nested = |levels: u32| {
        let mut list = small_drawing();
        for _ in 0..levels {
            list = filtered(drawing(list, false), |_| ());
        }
        list
    };
    assert!(read(&nested(1)).is_ok() && read(&nested(2)).is_ok());
    assert!(read(&nested(3)).is_err() && read(&nested(40)).is_err());
    // Una longitud que dice mas de lo que hay, en cualquier sitio: error, sin reservar ni fallar.
    let enc = codec::encode(&nested(2));
    for i in 0..enc.len() - 3 {
        for lie in [u32::MAX, 1 << 30, enc.len() as u32] {
            let mut bad = enc.clone();
            bad[i..i + 4].copy_from_slice(&lie.to_le_bytes());
            let _ = codec::decode(&bad, &|_| None);
        }
    }
    let tile = |from: Rect| {
        filtered(Primitive::Tile { input: Input::Source, from }, |b| {
            b.rect(Rect::new(0.0, 0.0, 8.0, 8.0), Color::BLACK);
        })
    };
    for bad in [f32::NAN, f32::INFINITY, 3.0e38] {
        for from in [Rect::new(bad, 0.0, 8.0, 8.0), Rect::new(0.0, 0.0, bad, 8.0), Rect::new(0.0, -bad, 8.0, bad)] {
            assert!(read(&tile(from)).is_err(), "{from:?}");
            // Sin pasar por el codigo, tampoco falla.
            draw(&tile(from));
        }
    }
    // Ruido que se repite con mosaicos y frecuencias disparatados.
    let noise = |frequency: f32, t: Rect| {
        let noise =
            Turbulence { frequency: (frequency, frequency), octaves: u32::MAX, seed: i32::MIN, fractal: false, stitch: Some(t), to_user: Transform::IDENTITY };
        filtered(Primitive::Turbulence(noise), |_| ())
    };
    for value in [f32::NAN, f32::INFINITY, f32::MAX, -f32::MAX, 1.0e30, -1.0e30, -1.0, 0.0, 1.0e-30] {
        for t in [Rect::new(value, value, 8.0, 8.0), Rect::new(0.0, 0.0, value, value), Rect::new(value, -value, value, 8.0)] {
            for frequency in [value, 0.3, 1.0e30] {
                draw(&noise(frequency, t));
            }
        }
    }
    // Luces y nucleos con numeros disparatados.
    let surface = |primitive| {
        filtered(primitive, |b| {
            b.rect(Rect::new(4.0, 4.0, 20.0, 20.0), Color::rgba(0, 0, 0, 200));
        })
    };
    for value in [f32::NAN, f32::INFINITY, -f32::INFINITY, f32::MAX, -1.0e30, 1.0e-40, 0.0] {
        let spot = Light::Spot { from: [value; 3], to: [-value; 3], exponent: value, cone: value };
        for light in [Light::Distant([value; 3]), Light::Point([value; 3]), spot] {
            for specular in [None, Some(value)] {
                let lit = Lighting { surface_scale: value, constant: value, ..lighting(light, specular) };
                let list = surface(Primitive::Lighting { input: Input::Source, lighting: Box::new(lit) });
                draw(&list);
                if let Ok(list) = read(&list) {
                    draw(&list);
                }
            }
        }
        for edge in [Edge::Duplicate, Edge::Wrap, Edge::None] {
            let bad = Convolution { divisor: value, bias: value, kernel: vec![value; 9], ..kernel(3, edge) };
            let list = surface(Primitive::Convolve { input: Input::Source, convolution: Box::new(bad) });
            draw(&list);
            if let Ok(list) = read(&list) {
                draw(&list);
            }
        }
    }
    // Un nucleo que no cuadra con sus medidas o pasa del tope no llega a aplicarse.
    let mismatched = Convolution { order: (u16::MAX, u16::MAX), ..kernel(3, Edge::Wrap) };
    let outside = Convolution { target: (9, 9), ..kernel(3, Edge::None) };
    for bad in [mismatched, outside, kernel(17, Edge::Duplicate)] {
        let list = surface(Primitive::Convolve { input: Input::Source, convolution: Box::new(bad) });
        draw(&list);
        if let Ok(list) = read(&list) {
            draw(&list);
        }
    }
    for far in [-1.0e7, -3.0, 0.0, 1.0e-9, 1.0e7] {
        for from in [Rect::new(far, far, 8.0, 8.0), Rect::new(0.0, 0.0, far, far), Rect::new(far, 0.0, far, 8.0)] {
            if let Ok(list) = read(&tile(from)) {
                draw(&list);
            }
        }
    }
}

fn kernel(n: u16, edge: Edge) -> Convolution {
    let values = (0..n * n).map(|i| f32::from(i % 3)).collect::<Vec<_>>();
    let divisor = values.iter().sum::<f32>().max(1.0);
    Convolution { order: (n, n), kernel: values, divisor, bias: 0.0, target: (n / 2, n / 2), edge, preserve_alpha: false }
}

fn lighting(light: Light, specular: Option<f32>) -> Lighting {
    Lighting { light, surface_scale: 4.0, constant: 1.0, specular, color: Color::rgb(255, 200, 100) }
}

/// Un grafo de filtro con todas las primitivas.
fn every_primitive() -> Arc<Graph> {
    use Input::{Source, SourceAlpha, Step as R};
    let primitives = vec![
        Primitive::Blur { input: SourceAlpha, x: 1.0, y: 1.0 },
        Primitive::Offset { input: R(0), dx: 2.0, dy: 3.0 },
        Primitive::Flood(Color::rgba(0, 120, 255, 200)),
        Primitive::Composite { top: R(2), bottom: R(1), operator: Porter::In },
        Primitive::Matrix { input: Source, m: Box::new([0.5, 0.0, 0.0, 0.0, 0.1, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]) },
        Primitive::Transfer { input: R(4), tables: Box::new([0, 1, 2, 3].map(|c| std::array::from_fn(|i| if c < 3 { 255 - i as u8 } else { i as u8 }))) },
        Primitive::Morphology { input: R(5), dilate: true, x: 1.0, y: 2.0 },
        Primitive::Blend { top: R(6), bottom: Source, mode: BlendMode::Multiply },
        Primitive::Arithmetic { top: R(7), bottom: R(3), k: [0.1, 0.8, 0.6, 0.0] },
        Primitive::DropShadow { input: R(8), offset: Point::new(-2.0, 1.0), x: 1.0, y: 0.5, color: Color::BLACK },
        Primitive::Tile { input: R(9), from: Rect::new(2.0, 2.0, 16.0, 16.0) },
        Primitive::Drawing(Drawing { list: Arc::new(small_drawing()), transform: Transform::IDENTITY, private: false }),
        Primitive::Turbulence(Turbulence { frequency: (0.1, 0.1), octaves: 2, seed: 3, fractal: true, stitch: None, to_user: Transform::IDENTITY }),
        Primitive::Displace { input: R(10), map: R(12), by: [6.0, 0.0, 0.0, 6.0], channels: (0, 1) },
        Primitive::Convolve { input: R(13), convolution: Box::new(kernel(3, Edge::Duplicate)) },
        Primitive::Lighting { input: SourceAlpha, lighting: Box::new(lighting(Light::Point([20.0, 20.0, 15.0]), Some(4.0))) },
        Primitive::Lighting { input: R(0), lighting: Box::new(lighting(Light::Distant([0.5, 0.5, 0.7]), None)) },
        Primitive::Merge(vec![R(3), R(9), R(11), R(13), R(14), R(15), R(16), Source]),
    ];
    let region = Rect::new(2.0, 2.0, 58.0, 56.0);
    let steps = primitives.into_iter().enumerate().map(|(i, primitive)| Step { primitive, area: region, linear: i % 2 == 0 }).collect();
    Arc::new(Graph { region, steps, private_source: false })
}

fn rich_list() -> DisplayList {
    let mut b = Builder::new().with_background(Color::rgb(250, 250, 250));
    b.rect(Rect::new(1.0, 1.0, 20.0, 10.0), Color::rgb(200, 10, 10));
    b.rounded_rect(Rect::new(5.0, 20.0, 30.0, 20.0), Radii::uniform(6.0), Color::rgb(10, 200, 10));
    b.border_uniform(Rect::new(30.0, 5.0, 30.0, 30.0), Radii::uniform(5.0), 3.0, Color::rgb(0, 0, 200), BorderStyle::Dashed);
    b.gradient_rect(
        Rect::new(0.0, 40.0, 64.0, 24.0),
        Gradient::linear(Point::new(0.0, 0.0), Point::new(64.0, 0.0), vec![(0.0, Color::BLACK), (1.0, Color::WHITE)]),
    );
    b.push_layer(0.7, BlendMode::Screen, vec![Filter::Blur(1.5), Filter::Sepia(0.5)]);
    let mut p = Path::new();
    p.move_to(2.0, 2.0).quad_to(30.0, 60.0, 60.0, 2.0).cubic_to(40.0, 10.0, 20.0, 50.0, 2.0, 2.0).close();
    b.fill_path(p.clone(), FillRule::EvenOdd, Color::rgba(0, 0, 0, 128));
    b.stroke_path(p.clone(), Stroke { width: 2.0, dashes: vec![3.0, 2.0], cap: LineCap::Round, ..Default::default() }, Color::rgb(255, 0, 255));
    b.push_clip_path(p, FillRule::NonZero);
    b.push_transform(Transform::rotate(0.3));
    b.box_shadow(Rect::new(10.0, 10.0, 20.0, 20.0), Radii::uniform(3.0), Point::new(2.0, 2.0), 4.0, 1.0, Color::rgba(0, 0, 0, 100), false);
    let img = Image::from_rgba(2, 1, &[255, 0, 0, 255, 0, 0, 255, 128]).unwrap();
    b.draw_image(&img, Rect::new(0.0, 0.0, 20.0, 20.0), ImageQuality::High);
    b.pattern(&img, Rect::new(2.0, 24.0, 40.0, 8.0), (true, false), ImageQuality::Low);
    b.pop_transform();
    b.pop_clip();
    b.pop_layer();
    b.push_filter(every_primitive());
    b.rounded_rect(Rect::new(20.0, 30.0, 30.0, 20.0), Radii::uniform(5.0), Color::rgba(220, 40, 90, 230));
    b.pop_layer();
    b.finish()
}

#[test]
fn codec_roundtrip_and_threads_equal() {
    let list = rich_list();
    let enc = codec::encode(&list);
    let dec = codec::decode(&enc, &|_| None).unwrap();
    assert_eq!(dec.items, list.items);
    let a = draw(&list);
    let b = draw(&dec);
    assert_eq!(a, b);
    // Mismo resultado con 1 y con 8 hilos y con otros tiles.
    let mut p1 = vec![0u8; (W * H * 4) as usize];
    Renderer::new(RenderOptions { threads: 1, tile_width: 64, tile_height: 64 }, 1 << 20, 1 << 20).render(&list, &mut p1, W, H, W as usize * 4, &[]);
    let mut p8 = vec![0u8; (W * H * 4) as usize];
    Renderer::new(RenderOptions { threads: 8, tile_width: 16, tile_height: 8 }, 1 << 20, 1 << 20).render(&list, &mut p8, W, H, W as usize * 4, &[]);
    assert_eq!(p1, p8);
    assert_eq!(p1, a);
}

#[test]
fn damage_and_scroll_match_full_repaint() {
    let base = rich_list();
    let shifted = |dy: f32| {
        let mut l = base.clone();
        let mut items = vec![Item::PushTransform(Transform::translate(0.0, dy))];
        items.append(&mut l.items);
        items.push(Item::PopTransform);
        l.items = items;
        l
    };
    let r = renderer(4);
    let mut px = vec![0u8; (W * H * 4) as usize];
    r.render(&shifted(0.0), &mut px, W, H, W as usize * 4, &[]);
    let exposed = scroll(&mut px, W, H, W as usize * 4, IRect::new(0, 0, W as i32, H as i32), 0, -10);
    assert_eq!(exposed, vec![IRect::new(0, 54, 64, 10)]);
    r.render(&shifted(-10.0), &mut px, W, H, W as usize * 4, &exposed);
    let mut full = vec![0u8; (W * H * 4) as usize];
    r.render(&shifted(-10.0), &mut full, W, H, W as usize * 4, &[]);
    assert_eq!(px, full);
    // Dano parcial: solo cambia la zona indicada.
    let mut b = Builder::new().with_background(Color::WHITE);
    b.rect(Rect::new(0.0, 0.0, 64.0, 64.0), Color::BLACK);
    let mut px2 = vec![7u8; (W * H * 4) as usize];
    r.render(&b.finish(), &mut px2, W, H, W as usize * 4, &[IRect::new(10, 10, 5, 5)]);
    assert_eq!(at(&px2, 12, 12), [0, 0, 0, 255]);
    assert_eq!(at(&px2, 20, 20), [7, 7, 7, 7]);
}

#[test]
fn decode_rejects_bad_input() {
    let enc = codec::encode(&rich_list());
    assert!(codec::decode(&enc[..enc.len() - 1], &|_| None).is_err());
    assert!(codec::decode(b"XXXX", &|_| None).is_err());
    // Indice de imagen fuera de rango.
    let mut b = Builder::new();
    b.push(Item::Image { image: ImageId(3), dest: Rect::new(0.0, 0.0, 1.0, 1.0), src: Rect::new(0.0, 0.0, 1.0, 1.0), quality: ImageQuality::High });
    assert_eq!(codec::decode(&codec::encode(&b.finish()), &|_| None).err(), Some(codec::DecodeError::BadIndex));
    // Un patron: indice fuera de rango, ejes repetidos o calidad que no existen.
    let pattern = |id| Item::Pattern { image: ImageId(id), area: Rect::new(0.0, 0.0, 8.0, 8.0), repeat_x: true, repeat_y: true, quality: ImageQuality::Low };
    let mut b = Builder::new();
    b.push(pattern(3));
    assert_eq!(codec::decode(&codec::encode(&b.finish()), &|_| None).err(), Some(codec::DecodeError::BadIndex));
    let mut b = Builder::new();
    b.image(&Image::from_rgba(1, 1, &[255, 0, 0, 255]).unwrap());
    b.push(pattern(0));
    let good = codec::encode(&b.finish());
    assert!(codec::decode(&good, &|_| None).is_ok());
    for (from_the_end, value) in [(2, 4), (1, 9)] {
        let mut bad = good.clone();
        let at = bad.len() - from_the_end;
        bad[at] = value;
        assert_eq!(codec::decode(&bad, &|_| None).err(), Some(codec::DecodeError::BadValue));
    }
    // Pila desequilibrada.
    let mut b = Builder::new();
    b.push(Item::PopLayer);
    assert_eq!(codec::decode(&codec::encode(&b.finish()), &|_| None).err(), Some(codec::DecodeError::Unbalanced));
    // Imagen con tamano declarado enorme y pocos bytes: sin reserva y con error.
    let mut d = Vec::new();
    d.extend_from_slice(b"RSDL");
    d.extend_from_slice(&1u32.to_le_bytes());
    d.extend_from_slice(&[0; 4]);
    d.extend_from_slice(&0u32.to_le_bytes());
    d.extend_from_slice(&1u32.to_le_bytes());
    d.extend_from_slice(&0u32.to_le_bytes());
    d.extend_from_slice(&30000u32.to_le_bytes());
    d.extend_from_slice(&30000u32.to_le_bytes());
    assert!(codec::decode(&d, &|_| None).is_err());
}

#[test]
fn fuzz_display_lists() {
    let enc = codec::encode(&rich_list());
    let r = renderer(2);
    let mut seed = 0x9E37_79B9u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let mut ok = 0;
    for i in 0..3000 {
        let mut m = enc.clone();
        let n = 1 + next() % 4;
        for _ in 0..n {
            let p = next() as usize % m.len();
            m[p] = next() as u8;
        }
        if i % 7 == 0 {
            let cut = next() as usize % m.len();
            m.truncate(cut);
        }
        if let Ok(list) = codec::decode(&m, &|_| None) {
            ok += 1;
            let mut px = vec![0u8; 32 * 32 * 4];
            r.render(&list, &mut px, 32, 32, 128, &[]);
        }
    }
    eprintln!("listas mutadas validas: {ok}");
    // Listas construidas con valores extremos.
    let mut b = Builder::new();
    b.rect(Rect::new(-1e7, -1e7, 2e7, 2e7), Color::BLACK);
    b.push_transform(Transform::new(1e6, 0.0, 0.0, 1e-6, 0.0, 0.0));
    b.rounded_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Radii::uniform(1e9), Color::BLACK);
    b.pop_transform();
    b.push_layer(f32::NAN, BlendMode::Hue, vec![Filter::Blur(1e9), Filter::DropShadow { offset: Point::new(1e9, -1e9), blur: 1e9, color: Color::BLACK }]);
    b.stroke_path(Path::rect(Rect::new(0.0, 0.0, 5.0, 5.0)), Stroke { width: 1e6, dashes: vec![0.0, 0.0], ..Default::default() }, Color::BLACK);
    b.pop_layer();
    // Patrones: areas y transformaciones que no caben, tambien tras pasar por el codec.
    let tile = Image::from_rgba(2, 2, &[255; 16]).unwrap();
    for scale in [1.0, 1e-38, 1e38, f32::INFINITY, f32::NAN] {
        for area in [
            Rect::new(0.0, 0.0, 8.0, 8.0),
            Rect::new(-1e38, -1e38, 2e38, 2e38),
            Rect::new(f32::NEG_INFINITY, 0.0, f32::INFINITY, 8.0),
            Rect::new(0.0, f32::NAN, 8.0, 8.0),
            Rect::new(1e38, 1e38, 1e38, 1e38),
        ] {
            b.push_transform(Transform::new(scale, 0.1, -0.1, scale, 3.0, 3.0));
            b.pattern(&tile, area, (true, true), ImageQuality::Low);
            b.pattern(&tile, area, (false, false), ImageQuality::Pixelated);
            b.pop_transform();
        }
    }
    let mut px = vec![0u8; 32 * 32 * 4];
    r.render(&b.finish(), &mut px, 32, 32, 128, &[]);
}

#[test]
fn inset_shadow_of_a_small_circle_hugs_its_edge() {
    let mut b = Builder::new().with_background(Color::WHITE);
    let r = Rect::new(4.0, 4.0, 12.0, 12.0);
    b.rounded_rect(r, Radii::uniform(6.0), Color::WHITE);
    b.box_shadow(r, Radii::uniform(6.0), Point::new(0.0, 1.0), 1.0, 0.0, Color::rgba(0, 0, 0, 255), true);
    let list = b.finish();
    let mut px = vec![0u8; 20 * 20 * 4];
    Renderer::new(RenderOptions { threads: 1, ..Default::default() }, 1 << 20, 1 << 16).render(&list, &mut px, 20, 20, 80, &[]);
    let at = |x: usize, y: usize| px[(y * 20 + x) * 4];
    for y in 4..16 {
        println!("{}", (4..16).map(|x| format!("{:4}", at(x, y))).collect::<String>());
    }
    // Arriba hay sombra; el centro y la mitad de abajo estan limpios.
    assert!(at(10, 4) < 200, "{}", at(10, 4));
    for (x, y) in [(10, 7), (10, 10), (9, 12), (12, 10)] {
        assert!(at(x, y) > 250, "({x}, {y}): {}", at(x, y));
    }
}

/// Un hueco transparente en lo ya pintado: recorte y capa vacia que conserva solo lo que
/// cubre. Asi deja el motor sitio al video, que se compone por debajo de la pagina.
#[test]
fn empty_destination_in_layer_punches_a_hole() {
    let mut b = white();
    b.rect(Rect::new(0.0, 0.0, 64.0, 64.0), Color::rgb(255, 0, 0));
    b.push_clip_rect(Rect::new(8.0, 8.0, 40.0, 20.0));
    b.push_layer(1.0, BlendMode::DestinationIn, Vec::new());
    b.pop_layer();
    b.pop_clip();
    // Lo pintado despues queda encima del hueco, con su alfa.
    b.rect(Rect::new(40.0, 8.0, 8.0, 8.0), Color::rgba(0, 0, 255, 128));
    let px = draw(&b.finish());
    assert_eq!(at(&px, 20, 20), [0, 0, 0, 0]);
    assert_eq!(at(&px, 8, 8), [0, 0, 0, 0]);
    assert_eq!(at(&px, 47, 27), [0, 0, 0, 0]);
    assert_eq!(at(&px, 4, 4), [0, 0, 255, 255]);
    assert_eq!(at(&px, 48, 20), [0, 0, 255, 255]);
    let over = at(&px, 44, 12);
    assert!(over[0] >= 127 && over[0] <= 129 && over[2] == 0 && over[3] >= 127 && over[3] <= 129, "{over:?}");
}

/// Un `backdrop-filter: blur(20px)` que cubre la ventana (la cortina de los menus de apple.com)
/// repintaba y desenfocaba lo de debajo una vez por baldosa, con margen: con baldosas de 256x32,
/// seis veces la ventana. Ahora se prepara una vez por fotograma para toda la zona (como mucho la
/// ventana y su margen); el resultado es el mismo con uno o varios hilos.
#[test]
fn window_wide_backdrop_blur_repaints_little_extra() {
    let (w, h) = (1200u32, 800u32);
    let mut b = white();
    for i in 0..40 {
        b.rect(Rect::new((i * 29 % 1100) as f32, (i * 53 % 700) as f32, 80.0, 60.0), Color::rgb(200, (i * 6) as u8, 40));
    }
    b.push(Item::Backdrop { rect: Rect::new(0.0, 0.0, w as f32, h as f32), radii: Radii::default(), filters: vec![Filter::Blur(20.0)] });
    let list = b.finish();
    let draw = |threads: usize| {
        let mut px = vec![0u8; (w * h * 4) as usize];
        let r = Renderer::new(RenderOptions { threads, ..RenderOptions::default() }, 1 << 20, 1 << 20);
        let stats = r.render(&list, &mut px, w, h, w as usize * 4, &[]);
        (px, stats)
    };
    let (one, stats) = draw(1);
    let area = u64::from(w * h);
    assert!(stats.filtered_px > 0 && stats.filtered_px <= area * 5 / 4, "repintado para el filtro: {} px para {area}", stats.filtered_px);
    assert!(one == draw(4).0, "mismo resultado con varios hilos");
}

/// Un `drop-shadow` desplazado miles de pixeles trae la sombra de lo que esta fuera (el truco de
/// recolorear un icono) y nunca hace desaparecer el contenido.
#[test]
fn drop_shadow_from_far_away() {
    let draw_one = |content: Rect, offset: Point, blur: f32| {
        let mut b = white();
        b.push_layer(1.0, BlendMode::Normal, vec![Filter::DropShadow { offset, blur, color: Color::rgb(255, 0, 0) }]);
        b.rect(content, Color::BLACK);
        b.pop_layer();
        draw(&b.finish())
    };
    let (red, black, white_px) = ([0, 0, 255, 255], [0, 0, 0, 255], [255, 255, 255, 255]);
    let here = Rect::new(10.0, 10.0, 20.0, 20.0);
    for (dx, dy) in [(5000.0, 0.0), (-5000.0, 0.0), (0.0, 9000.0), (10000.0, 0.0), (-3000.0, -3000.0)] {
        // La forma fuera y su sombra dentro.
        let px = draw_one(here.translate(-dx, -dy), Point::new(dx, dy), 0.0);
        assert_eq!(at(&px, 20, 20), red, "sombra desde {dx} {dy}");
        assert_eq!(at(&px, 40, 20), white_px, "junto a la sombra {dx} {dy}");
        // La forma dentro y su sombra fuera.
        let px = draw_one(here, Point::new(dx, dy), 4.0);
        assert_eq!(at(&px, 20, 20), black, "forma con sombra a {dx} {dy}");
    }
    // Desplazamientos que no caben en ninguna capa: la forma sale igual.
    for v in [1e9, -1e9, 1e38, -1e38, f32::INFINITY] {
        for offset in [Point::new(v, 0.0), Point::new(0.0, v), Point::new(v, v)] {
            let px = draw_one(here, offset, 200.0);
            assert_eq!(at(&px, 20, 20), black, "forma con sombra a {offset:?}");
        }
    }
    // Con desenfoque despues de la sombra, el desenfoque toma tambien de la sombra traida.
    let mut b = white();
    let shadow = Filter::DropShadow { offset: Point::new(5000.0, 0.0), blur: 0.0, color: Color::rgb(255, 0, 0) };
    b.push_layer(1.0, BlendMode::Normal, vec![shadow, Filter::Blur(2.0)]);
    b.rect(here.translate(-5000.0, 0.0), Color::BLACK);
    b.pop_layer();
    let px = draw(&b.finish());
    assert_eq!(at(&px, 20, 20), red);
    assert!(at(&px, 9, 20)[0] < 255, "el borde desenfocado");
}

/// Una sombra con un desenfoque enorme no rasteriza el margen entero del desenfoque en cada
/// baldosa: lo que se trabaja queda en unas pocas veces lo que se ve.
#[test]
fn huge_shadow_blur_is_bounded() {
    let (w, h) = (800u32, 600u32);
    let r = Renderer::new(RenderOptions { threads: 1, ..Default::default() }, 1 << 20, 1 << 20);
    for inset in [false, true] {
        for spread in [0.0, 1e9] {
            let mut b = white();
            b.box_shadow(Rect::new(50.0, 50.0, 200.0, 100.0), Radii::uniform(20.0), Point::new(0.0, 0.0), 1e9, spread, Color::BLACK, inset);
            let mut px = vec![0u8; (w * h * 4) as usize];
            let stats = r.render(&b.finish(), &mut px, w, h, w as usize * 4, &[]);
            let area = u64::from(w * h);
            assert!(stats.filtered_px <= area * 6, "trabajado para la sombra: {} px para {area}", stats.filtered_px);
        }
    }
}

/// La sombra rasterizada a resolucion reducida es la misma se pinte en una baldosa o en muchas.
#[test]
fn large_shadow_blur_has_no_seams() {
    let (w, h) = (256u32, 256u32);
    let draw = |tile: (u32, u32), inset: bool| {
        let r = Renderer::new(RenderOptions { threads: 1, tile_width: tile.0, tile_height: tile.1 }, 1 << 20, 1 << 20);
        let mut b = white();
        b.box_shadow(Rect::new(60.0, 60.0, 136.0, 136.0), Radii::uniform(30.0), Point::new(0.0, 0.0), 60.0, 0.0, Color::BLACK, inset);
        let mut px = vec![0u8; (w * h * 4) as usize];
        r.render(&b.finish(), &mut px, w, h, w as usize * 4, &[]);
        px
    };
    for inset in [false, true] {
        let (one, many) = (draw((256, 256), inset), draw((64, 16), inset));
        let worst = one.iter().zip(&many).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(worst <= 3, "costuras entre baldosas: {worst}");
        // Justo en el borde recto, media sombra.
        let edge = one[((128 * w + if inset { 62 } else { 58 }) * 4) as usize];
        assert!((90..=200).contains(&edge), "borde: {edge}");
    }
}
