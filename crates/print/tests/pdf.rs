//! El PDF que sale se abre con el lector propio (`sillar-pdf`) y se compara con la hoja pintada; el
//! texto se saca de sus codigos y sus `ToUnicode`.
#![forbid(unsafe_code)]

use sillar_compose::paper::PrintedPage;
use sillar_css::PageBox;
use sillar_gfx::render::{RenderOptions, Renderer};
use sillar_gfx::{
    BlendMode, BorderSide, BorderStyle, Builder, Color, DisplayList, FillRule, Filter, GlyphInstance, Gradient, Image, ImageQuality, Item, Path, Point, Radii,
    Rect, Stroke, Transform,
};
use sillar_pdf::{Document, Limits as PdfLimits, NoFonts, Object};
use sillar_print::{Date, Error, Limits, Link, Report, Settings, Writer};
use sillar_text::Font;
use sillar_text::shape::{ShapeParams, shape};
use sillar_text::unicode::Script;
use std::collections::BTreeMap;
use std::sync::Arc;

const W: u32 = 200;
const H: u32 = 200;
const BLACK: Color = Color { r: 0, g: 0, b: 0, a: 255 };
const RED: Color = Color { r: 220, g: 30, b: 30, a: 255 };
const BLUE: Color = Color { r: 30, g: 60, b: 200, a: 255 };

/// Dice que la prueba se omite. Por `stderr` directo: el arnes retiene `eprintln!`.
fn omitted(why: &str) {
    let test = std::thread::current().name().unwrap_or("?").to_string();
    let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("OMITIDA {test}: {why}\n").as_bytes());
}

fn system_font(name: &str) -> Option<Vec<u8>> {
    let windows = std::env::var_os("WINDIR").map_or_else(|| "C:\\Windows".into(), std::path::PathBuf::from);
    let data = std::fs::read(windows.join("Fonts").join(name)).ok();
    if data.is_none() {
        omitted("falta la fuente");
    }
    data
}

fn font(name: &str) -> Option<Font> {
    Font::from_bytes(system_font(name)?, 0).ok()
}

fn page(list: DisplayList) -> PrintedPage {
    PrintedPage { list: Arc::new(list), paper: PageBox { width: W as f32, height: H as f32, margin: [0.0; 4] } }
}

fn white() -> Builder {
    Builder::new().with_background(Color::WHITE)
}

/// Los glifos de `text` desde `(x, y)`; devuelve tambien donde acaban.
fn line(font: &Font, text: &str, size: f32, x: f32, y: f32) -> (Vec<GlyphInstance>, f32) {
    let rtl = text.chars().any(|c| ('\u{590}'..'\u{8FF}').contains(&c));
    let params = ShapeParams { size, rtl, script: if rtl { Script::ARABIC } else { Script::LATIN }, lang: None, features: &[] };
    let mut pen = x;
    let glyphs = shape(font, text, 0, &params)
        .iter()
        .map(|g| {
            let glyph = GlyphInstance { id: g.id, x: pen + g.x_offset, y: y + g.y_offset };
            pen += g.x_advance;
            glyph
        })
        .collect();
    (glyphs, pen)
}

fn write(pages: &[PrintedPage], settings: &Settings, links: &[Link]) -> Result<(Vec<u8>, Report), Error> {
    let mut writer = Writer::new(Vec::new(), settings)?;
    for p in pages {
        writer.page(p, links, &mut || false)?;
    }
    writer.finish(&mut || false)
}

fn pdf(list: DisplayList) -> (Vec<u8>, Report) {
    write(&[page(list)], &Settings::default(), &[]).expect("se escribe")
}

fn open(bytes: &[u8]) -> Document {
    let document = Document::open(bytes.to_vec(), PdfLimits::default()).expect("se abre");
    assert!(!document.was_repaired(), "el indice de objetos esta bien");
    document
}

fn raster(list: &DisplayList) -> Vec<u8> {
    let mut pixels = vec![0u8; (W * H * 4) as usize];
    let renderer = Renderer::new(RenderOptions { threads: 1, ..Default::default() }, 1 << 20, 1 << 20);
    renderer.render(list, &mut pixels, W, H, (W * 4) as usize, &[]);
    pixels
}

/// La primera hoja del PDF, pintada por `sillar-pdf` al tamano de la lista.
fn printed(bytes: &[u8]) -> Vec<u8> {
    let document = open(bytes);
    let pages = document.pages().expect("hay hojas");
    let out = document.render(&pages[0], 4.0 / 3.0, &NoFonts);
    assert!(out.error.is_none(), "{:?}", out.error);
    assert_eq!((out.width, out.height, out.skipped), (W, H, 0));
    raster(&out.list)
}

/// Pixeles que difieren mucho y diferencia media por canal.
fn difference(a: &[u8], b: &[u8]) -> (usize, f32) {
    let far = a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 96)).count();
    let sum: u64 = a.iter().zip(b).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
    (far, sum as f32 / a.len() as f32)
}

/// El PDF se ve como la lista, salvo el suavizado de los bordes.
fn looks_like(list: DisplayList, what: &str) -> (Vec<u8>, Report) {
    looks_within(list, what, (W * H) as usize / 200, 2.0)
}

/// Como [`looks_like`], con su margen.
fn looks_within(list: DisplayList, what: &str, far_most: usize, mean_most: f32) -> (Vec<u8>, Report) {
    let screen = raster(&list);
    let (bytes, report) = pdf(list);
    let seen = printed(&bytes);
    let (far, mean) = difference(&screen, &seen);
    assert!(far <= far_most && mean < mean_most, "{what}: {far} pixeles distintos, media {mean}");
    (bytes, report)
}

fn checker(side: u32) -> Arc<Image> {
    let mut data = Vec::new();
    for y in 0..side {
        for x in 0..side {
            let on = (x / 8 + y / 8) % 2 == 0;
            data.extend_from_slice(if on { &[200, 60, 30, 255] } else { &[0, 64, 0, 128] });
        }
    }
    Image::new(side, side, data).expect("la imagen")
}

#[test]
fn shapes_images_and_layers_look_the_same() {
    let mut b = white();
    b.rect(Rect::new(10.0, 10.0, 60.0, 40.0), RED);
    b.rounded_rect(Rect::new(80.0, 10.0, 60.0, 40.0), Radii::uniform(12.0), Color { a: 128, ..BLUE });
    let mut path = Path::new();
    path.move_to(150.0, 50.0).quad_to(170.0, 0.0, 190.0, 50.0).cubic_to(185.0, 70.0, 160.0, 70.0, 150.0, 50.0).close();
    b.fill_path(path, FillRule::NonZero, BLACK);
    let mut wave = Path::new();
    wave.move_to(10.0, 70.0).line_to(60.0, 90.0).line_to(110.0, 70.0);
    b.stroke_path(wave, Stroke { width: 6.0, dashes: vec![14.0, 6.0], ..Default::default() }, BLUE);
    let side = |width, color| BorderSide { width, color, style: BorderStyle::Solid };
    b.border(Rect::new(120.0, 65.0, 70.0, 40.0), Radii::uniform(10.0), [side(4.0, BLACK); 4]);
    b.border(Rect::new(10.0, 100.0, 70.0, 40.0), Radii::default(), [side(8.0, RED), side(4.0, BLUE), side(6.0, BLACK), side(2.0, RED)]);
    let image = checker(32);
    b.draw_image(&image, Rect::new(90.0, 110.0, 48.0, 48.0), ImageQuality::Pixelated);
    b.draw_image_part(&image, Rect::new(8.0, 0.0, 16.0, 16.0), Rect::new(145.0, 110.0, 40.0, 40.0), ImageQuality::Pixelated);
    b.push_clip_rounded_rect(Rect::new(10.0, 150.0, 70.0, 40.0), Radii::uniform(20.0));
    b.push_transform(Transform::new(0.9, 0.3, -0.3, 0.9, 40.0, 130.0));
    b.rect(Rect::new(0.0, 0.0, 40.0, 40.0), BLUE);
    b.pop_transform();
    b.pop_clip();
    // Dos cuadros que se pisan dentro de una capa: el alfa es del grupo, no de cada uno.
    b.push_layer(0.5, BlendMode::Normal, vec![]);
    b.rect(Rect::new(100.0, 165.0, 40.0, 25.0), RED);
    b.rect(Rect::new(120.0, 170.0, 40.0, 25.0), BLUE);
    b.pop_layer();
    b.push_layer(1.0, BlendMode::Multiply, vec![]);
    b.rect(Rect::new(30.0, 30.0, 70.0, 30.0), Color { r: 90, g: 200, b: 90, a: 255 });
    b.pop_layer();
    let (_, report) = looks_like(b.finish(), "vectores");
    assert_eq!(report.rasterized, 0);
}

#[test]
fn a_pattern_comes_out_as_an_image() {
    let mut b = white();
    b.push_transform(Transform::new(0.9, 0.3, -0.3, 0.9, 40.0, 30.0));
    b.pattern(&checker(16), Rect::new(0.0, 0.0, 90.0, 70.0), (true, true), ImageQuality::Low);
    b.pop_transform();
    let (_, report) = looks_within(b.finish(), "patron", (W * H) as usize / 100, 4.0);
    assert_eq!(report.rasterized, 1);
}

#[test]
fn what_pdf_cannot_say_comes_out_as_an_image() {
    let mut b = white();
    let stops = vec![(0.0, RED), (1.0, BLUE)];
    b.rect(Rect::new(10.0, 10.0, 80.0, 40.0), sillar_gfx::Paint::Gradient(Arc::new(Gradient::linear(Point::new(10.0, 10.0), Point::new(90.0, 10.0), stops))));
    b.box_shadow(Rect::new(110.0, 15.0, 60.0, 30.0), Radii::uniform(6.0), Point::new(4.0, 6.0), 10.0, 0.0, BLACK, false);
    b.rect(Rect::new(110.0, 15.0, 60.0, 30.0), Color::WHITE);
    b.push_layer(1.0, BlendMode::Normal, vec![Filter::Blur(3.0)]);
    b.rect(Rect::new(20.0, 70.0, 50.0, 30.0), RED);
    b.pop_layer();
    // Una mascara: de la capa solo queda lo que cubre la elipse.
    b.push_layer(1.0, BlendMode::Normal, vec![]);
    b.rect(Rect::new(100.0, 70.0, 80.0, 50.0), BLUE);
    b.push_layer(1.0, BlendMode::DestinationIn, vec![]);
    b.fill_path(Path::ellipse(Point::new(140.0, 95.0), 30.0, 20.0), FillRule::NonZero, BLACK);
    b.pop_layer();
    b.pop_layer();
    b.rect(Rect::new(10.0, 130.0, 100.0, 60.0), RED);
    b.push(Item::Backdrop { rect: Rect::new(40.0, 120.0, 100.0, 60.0), radii: Radii::uniform(8.0), filters: vec![Filter::Invert(1.0)] });
    // Con transparencia, repetido o conico: tampoco.
    let fading = vec![(0.0, RED), (1.0, Color { a: 0, ..RED })];
    let ends = (Point::new(120.0, 140.0), Point::new(190.0, 140.0));
    b.rect(Rect::new(150.0, 130.0, 40.0, 20.0), sillar_gfx::Paint::Gradient(Arc::new(Gradient::linear(ends.0, ends.1, fading))));
    let pair = vec![(0.0, RED), (1.0, BLUE)];
    let conic = Gradient::conic(Point::new(170.0, 175.0), 0.0, pair);
    b.rect(Rect::new(150.0, 160.0, 40.0, 30.0), sillar_gfx::Paint::Gradient(Arc::new(conic)));
    let (_, report) = looks_like(b.finish(), "imagenes de reserva");
    assert_eq!(report.rasterized, 6);
}

#[test]
fn opaque_gradients_stay_vectors() {
    let paint = |g: Gradient| sillar_gfx::Paint::Gradient(Arc::new(g));
    let green = Color { r: 20, g: 150, b: 60, a: 255 };
    let mut b = white();
    // Con un corte en medio y sin llegar a los extremos.
    let stops = vec![(0.2, RED), (0.5, BLUE), (0.5, green), (0.8, BLACK)];
    let across = Gradient::linear(Point::new(10.0, 10.0), Point::new(180.0, 40.0), stops);
    b.rounded_rect(Rect::new(10.0, 10.0, 170.0, 60.0), Radii::uniform(10.0), paint(across.clone()));
    let oval = Gradient::radial(Point::new(60.0, 130.0), 50.0, 30.0, vec![(0.0, RED), (1.0, BLUE)]);
    b.rect(Rect::new(10.0, 90.0, 100.0, 80.0), paint(oval));
    b.fill_path(Path::ellipse(Point::new(155.0, 130.0), 35.0, 45.0), FillRule::NonZero, paint(across));
    let (bytes, report) = looks_like(b.finish(), "degradados");
    assert_eq!(report.rasterized, 0);
    let text = String::from_utf8_lossy(&bytes);
    assert_eq!(text.matches("/ShadingType").count(), 2, "el mismo degradado se escribe una vez");

    // Paradas mas juntas de lo que se escribe no dan limites repetidos, que la norma no admite.
    let close = vec![(0.3, RED), (0.30003, BLUE), (0.30006, green), (0.7, BLACK), (0.70004, RED)];
    let mut b = white();
    b.rect(Rect::new(0.0, 0.0, 200.0, 20.0), paint(Gradient::linear(Point::new(0.0, 0.0), Point::new(200.0, 0.0), close)));
    let (bytes, _) = looks_like(b.finish(), "paradas juntas");
    let text = String::from_utf8_lossy(&bytes);
    let bounds = text.split_once("/Bounds [").and_then(|(_, rest)| rest.split_once(']')).expect("tiene limites").0;
    let bounds: Vec<f32> = bounds.split_whitespace().map(|v| v.parse().unwrap()).collect();
    assert!(bounds.len() == 3 && bounds.windows(2).all(|w| w[0] < w[1]), "{bounds:?}");
}

/// El texto de la primera hoja en el orden de sus glifos, con una linea por cada vez que cambian
/// de altura, leyendo los codigos y los `ToUnicode` como un lector cualquiera.
fn extract(bytes: &[u8]) -> Vec<String> {
    let document = open(bytes);
    let pages = document.pages().expect("hay hojas");
    let resources = pages[0].resources.as_deref().and_then(Object::as_dict).cloned().expect("recursos");
    let fonts = document.get_key(&resources, "Font").unwrap().and_then(|f| f.as_dict().cloned()).unwrap_or_default();
    let mut maps = BTreeMap::new();
    for (name, object) in fonts.0.iter() {
        let font = document.resolve(object).unwrap().as_dict().cloned().expect("una fuente");
        let Some(Object::Stream(cmap)) = document.get_key(&font, "ToUnicode").unwrap() else { panic!("sin ToUnicode") };
        let cmap = String::from_utf8(document.stream_bytes(&cmap).unwrap()).unwrap();
        let hex = |s: &str| u32::from_str_radix(s.trim_matches(['<', '>']), 16).unwrap();
        let map: BTreeMap<u32, String> = cmap
            .lines()
            .filter_map(|l| l.split_once("> <"))
            .filter(|(code, _)| code.len() == 3)
            .map(|(code, text)| {
                let units: Vec<u16> = text.trim_end_matches('>').as_bytes().chunks(4).map(|c| hex(std::str::from_utf8(c).unwrap()) as u16).collect();
                (hex(code), String::from_utf16(&units).unwrap())
            })
            .filter(|(code, _)| *code > 0)
            .collect();
        maps.insert(String::from_utf8_lossy(name).into_owned(), map);
    }
    let Some(Object::Stream(content)) = document.get_key(&pages[0].dict, "Contents").unwrap() else { panic!("sin contenido") };
    let content = String::from_utf8(document.stream_bytes(&content).unwrap()).unwrap();
    let (mut lines, mut height, mut current) = (Vec::<String>::new(), None, String::new());
    for l in content.lines() {
        let words: Vec<&str> = l.split_whitespace().collect();
        match words.last().copied() {
            Some("Tf") => current = words[0].trim_start_matches('/').to_string(),
            Some("Tm") if height != Some(words[5].to_string()) => {
                height = Some(words[5].to_string());
                lines.push(String::new());
            }
            Some("Tj") => {
                let codes = words[0].trim_matches(['<', '>']);
                for i in (0..codes.len()).step_by(2) {
                    let code = u32::from_str_radix(&codes[i..i + 2], 16).unwrap();
                    lines.last_mut().expect("tras un Tm").push_str(&maps[&current][&code]);
                }
            }
            _ => {}
        }
    }
    lines
}

#[test]
fn text_looks_the_same_and_can_be_searched() {
    let (Some(arial), Some(calibri)) = (font("arial.ttf"), font("calibri.ttf")) else { return };
    let mut b = white();
    let texts = ["Hola, señor: ¿qué tal? 1234", "office fluffy", "سلام"];
    b.glyphs(&arial, 13.0, BLACK, line(&arial, texts[0], 13.0, 8.0, 30.0).0);
    b.glyphs(&calibri, 20.0, BLUE, line(&calibri, texts[1], 20.0, 8.0, 70.0).0);
    let arabic = line(&arial, texts[2], 24.0, 8.0, 120.0).0;
    b.glyphs(&arial, 24.0, RED, arabic);
    // La ligadura es un solo glifo, y aun asi se leen sus dos letras.
    assert!(line(&calibri, "ffi", 20.0, 0.0, 0.0).0.len() < 3);
    let list = b.finish();
    let (bytes, _) = looks_like(list, "texto");
    // Los glifos van en el orden en que se ven: el arabe, de izquierda a derecha.
    let backwards = "\u{645}\u{644}\u{627}\u{633}";
    assert_eq!(extract(&bytes), [texts[0], texts[1], backwards]);
    // Solo van los glifos usados: mucho menos que las fuentes enteras.
    assert!(bytes.len() < 120_000, "{}", bytes.len());
}

#[test]
fn synthetic_styles_and_variations_still_read() {
    let (Some(arial), Some(variable)) = (font("arial.ttf"), font("bahnschrift.ttf")) else { return };
    let condensed = variable.with_variations(&[(sillar_text::font::Tag(*b"wdth"), 75.0), (sillar_text::font::Tag(*b"wght"), 700.0)]);
    let mut b = white();
    for (i, (bold, italic)) in [(true, false), (false, true)].into_iter().enumerate() {
        let y = 40.0 + 40.0 * i as f32;
        let glyphs = line(&arial, "Negrita y cursiva", 18.0, 8.0, y).0;
        let font = b.font(&arial);
        b.push(Item::Glyphs { font, size: 18.0, color: BLACK, bold, italic, glyphs: glyphs.into() });
    }
    b.glyphs(&condensed, 24.0, BLACK, line(&condensed, "Variable 700", 24.0, 8.0, 140.0).0);
    // La negrita fingida de pantalla engorda solo a lo ancho, y un trazo de menos de un pixel se
    // pinta de uno: a este tamano se nota.
    let (bytes, _) = looks_within(b.finish(), "estilos", 600, 3.0);
    assert_eq!(extract(&bytes), ["Negrita y cursiva", "Negrita y cursiva", "Variable 700"]);
    assert!(String::from_utf8_lossy(&bytes).contains("/Subtype /Type3"));
}

#[test]
fn color_glyphs_keep_their_colors() {
    let Some(emoji) = font("seguiemj.ttf") else { return };
    let mut b = white();
    let glyphs = line(&emoji, "\u{1F600}\u{2764}", 48.0, 20.0, 80.0).0;
    b.glyphs(&emoji, 48.0, BLACK, glyphs);
    let (bytes, _) = looks_like(b.finish(), "color");
    assert_eq!(extract(&bytes), ["\u{1F600}\u{2764}"]);
}

/// Donde empieza y cuanto ocupa una tabla de un sfnt.
fn table(data: &[u8], tag: &[u8; 4]) -> (usize, usize) {
    let record = data.windows(4).take(600).position(|w| w == tag).expect("tiene la tabla");
    let word = |at: usize| u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
    (word(record + 8), word(record + 12))
}

/// La fuente con esos permisos de incrustacion (`OS/2.fsType`).
fn with_permissions(mut data: Vec<u8>, permissions: u16) -> Font {
    let at = table(&data, b"OS/2").0 + 8;
    data[at..at + 2].copy_from_slice(&permissions.to_be_bytes());
    Font::from_bytes(data, 0).unwrap()
}

#[test]
fn the_least_restrictive_permission_of_a_font_rules() {
    let Some(data) = system_font("arial.ttf") else { return };
    // 2: restringida; 4 y 8: vista previa y editable, que mandan sobre 2 (6); 0x100: sin recortes;
    // 0x200: solo mapas de bits.
    for (permissions, outlines) in [(0, false), (2, true), (4, false), (6, false), (8, false), (0xA, false), (0x100, true), (0x200, true), (0x104, true)] {
        let font = with_permissions(data.clone(), permissions);
        let mut b = white();
        b.glyphs(&font, 20.0, BLACK, line(&font, "Permiso", 20.0, 8.0, 40.0).0);
        let (bytes, report) = pdf(b.finish());
        let embedded = String::from_utf8_lossy(&bytes).contains("/FontFile2");
        assert_eq!((!report.outlined.is_empty(), embedded), (outlines, !outlines), "{permissions:#x}");
    }
}

#[test]
fn a_font_that_forbids_embedding_goes_as_outlines() {
    let Some(data) = system_font("arial.ttf") else { return };
    let restricted = with_permissions(data, 2);
    let mut b = white();
    let glyphs = line(&restricted, "Restringida", 32.0, 8.0, 100.0).0;
    b.glyphs(&restricted, 32.0, BLACK, glyphs);
    let (bytes, report) = looks_like(b.finish(), "restringida");
    assert_eq!(report.outlined, ["Arial"]);
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("/FontFile") && !text.contains("/TrueType") && text.contains("/Subtype /Form"));
    assert_eq!(extract(&bytes), ["Restringida"]);
}

#[test]
fn an_image_is_written_once_and_a_photo_loses_what_is_not_picture() {
    let image = checker(32);
    let one = || {
        let mut b = white();
        b.draw_image(&image, Rect::new(10.0, 10.0, 32.0, 32.0), ImageQuality::Low);
        page(b.finish())
    };
    let (bytes, report) = write(&[one(), one(), one()], &Settings::default(), &[]).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert_eq!((report.pages, text.matches("/Subtype /Image").count()), (3, 2), "la imagen y su alfa");

    // Un JPEG con lugar, comentario y algo detras del final.
    let rgba: Vec<u8> = (0..64u32 * 48).flat_map(|i| [(i % 64 * 4) as u8, 128, (i / 64 * 5) as u8, 255]).collect();
    let jpeg = sillar_image::encode_jpeg(64, 48, &rgba, sillar_image::PixelFormat::Straight, 0.9).unwrap();
    let extra = |marker: u8, body: &[u8]| [&[0xFF, marker][..], &(body.len() as u16 + 2).to_be_bytes(), body].concat();
    let dirty = [&jpeg[..2], &extra(0xE1, b"Exif\0\0MM\0*\0\0\0\x08\0\0SECRET-PLACE"), &extra(0xFE, b"SECRET-NOTE"), &jpeg[2..], b"SECRET-TAIL"].concat();
    let decoded = sillar_image::decode(&dirty, &sillar_image::Limits::default()).unwrap();
    let photo = Image::from_rgba(64, 48, &decoded.rgba).unwrap();
    let mut b = white();
    b.draw_image(&photo, Rect::new(10.0, 10.0, 64.0, 48.0), ImageQuality::Pixelated);
    let list = b.finish();
    let screen = raster(&list);
    let mut writer = Writer::new(Vec::new(), &Settings::default()).unwrap();
    writer.original(&photo, dirty.into());
    writer.page(&page(list), &[], &mut || false).unwrap();
    let (bytes, _) = writer.finish(&mut || false).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/DCTDecode") && !text.contains("SECRET"), "{}", text.contains("SECRET"));
    let (far, mean) = difference(&screen, &printed(&bytes));
    assert!(far == 0 && mean < 1.0, "{far} {mean}");
}

#[test]
fn the_same_page_gives_the_same_bytes_and_only_what_the_page_says() {
    let Some(arial) = font("arial.ttf") else { return };
    let make = || {
        let mut b = white();
        b.glyphs(&arial, 16.0, BLACK, line(&arial, "Igual", 16.0, 8.0, 30.0).0);
        b.draw_image(&checker(16), Rect::new(10.0, 50.0, 16.0, 16.0), ImageQuality::High);
        page(b.finish())
    };
    let link = |url: &str| Link { area: Rect::new(10.0, 10.0, 50.0, 20.0), url: url.into() };
    let long = format!("https://example.com/{}", "a".repeat(4000));
    let links = [
        link("https://example.com/a (b)?q=ñ"),
        link("MAILTO:nobody@example.com"),
        link("javascript:alert(1)"),
        link("file:///c:/secret"),
        link("/relative"),
        link(&long),
    ];
    let settings = Settings {
        title: "Titulo) >> /JS (x\u{0}\n".repeat(200),
        created: Some(Date { year: 2030, month: 1, day: 2, hour: 3, minute: 4, second: 5 }),
        ..Default::default()
    };
    let (bytes, report) = write(&[make()], &settings, &links).unwrap();
    assert_eq!(write(&[make()], &settings, &links).unwrap().0, bytes);
    assert_eq!(report.dropped_links, 4);
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/CreationDate (D:20300102030405Z)"));
    for forbidden in ["javascript", "file:", "/JS", "/Producer", "/Creator", "/Author", "Windows", "/EmbeddedFile", "/OpenAction", "/AA ", "/AA<"] {
        assert!(!text.contains(forbidden), "{forbidden}");
    }
    let document = open(&bytes);
    let pages = document.pages().unwrap();
    let annotations = document.get_key(&pages[0].dict, "Annots").unwrap().and_then(|a| a.as_array().map(<[Object]>::to_vec)).unwrap();
    let urls: Vec<String> = annotations
        .iter()
        .map(|a| {
            let a = document.resolve(a).unwrap().as_dict().cloned().unwrap();
            let action = document.get_key(&a, "A").unwrap().and_then(|a| a.as_dict().cloned()).unwrap();
            match document.get_key(&action, "URI").unwrap() {
                Some(Object::Str(s)) => String::from_utf8(s).unwrap(),
                other => panic!("{other:?}"),
            }
        })
        .collect();
    assert_eq!(urls, ["https://example.com/a%20(b)?q=%C3%B1", "MAILTO:nobody@example.com"]);
}

#[test]
fn hostile_lists_and_limits_are_refused_or_survived() {
    let mut b = white();
    // Numeros que no lo son, cajas enormes, matrices sin vuelta y capas que no se cierran.
    b.rect(Rect::new(f32::NAN, 0.0, f32::INFINITY, 10.0), RED);
    b.rect(Rect::new(-1e30, -1e30, 2e30, 2e30), Color { a: 1, ..RED });
    let mut list = b.finish();
    list.items.push(Item::PushTransform(Transform::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0)));
    list.items.push(Item::BoxShadow {
        rect: Rect::new(0.0, 0.0, 1e9, 1e9),
        radii: Radii::default(),
        offset: Point::new(0.0, 0.0),
        blur: 1e9,
        spread: 0.0,
        color: BLACK,
        inset: false,
    });
    list.items.push(Item::PopTransform);
    list.items.push(Item::PopLayer);
    list.items.push(Item::PushTransform(Transform::scale(f32::NAN, 1.0)));
    list.items.push(Item::Rect { rect: Rect::new(0.0, 0.0, 10.0, 10.0), paint: RED.into() });
    list.items.push(Item::PopTransform);
    for _ in 0..10_000 {
        list.items.push(Item::PushLayer { opacity: 0.5, blend: BlendMode::Multiply, filters: vec![] });
    }
    list.items.push(Item::Rect { rect: Rect::new(10.0, 10.0, 10.0, 10.0), paint: BLUE.into() });
    let (bytes, _) = pdf(list);
    let document = open(&bytes);
    document.render(&document.pages().unwrap()[0], 1.0, &NoFonts);

    let blank = || page(white().finish());
    let with = |limits: Limits, pages: usize| {
        let list: Vec<PrintedPage> = (0..pages).map(|_| blank()).collect();
        write(&list, &Settings { limits, ..Default::default() }, &[])
    };
    assert!(with(Limits { pages: 2, ..Default::default() }, 2).is_ok());
    assert!(matches!(with(Limits { pages: 2, ..Default::default() }, 3), Err(Error::TooLarge)));
    assert!(matches!(with(Limits { bytes: 600, ..Default::default() }, 3), Err(Error::TooLarge)));
    let mut b = white();
    b.draw_image(&checker(64), Rect::new(0.0, 0.0, 64.0, 64.0), ImageQuality::Low);
    let small = Settings { limits: Limits { image_bytes: 1000, ..Default::default() }, ..Default::default() };
    assert!(matches!(write(&[page(b.finish())], &small, &[]), Err(Error::TooLarge)));
    let mut writer = Writer::new(Vec::new(), &Settings::default()).unwrap();
    assert!(matches!(writer.page(&blank(), &[], &mut || true), Err(Error::Cancelled)));
    // Tambien a mitad de una hoja con muchos trazos: se pregunta cada tantas ordenes.
    let mut b = white();
    for i in 0..5000u32 {
        b.rect(Rect::new((i % 100) as f32, (i / 100) as f32, 1.0, 1.0), BLACK);
    }
    let many = page(b.finish());
    let mut asked = 0;
    let stop = &mut || {
        asked += 1;
        asked == 3
    };
    let mut writer = Writer::new(Vec::new(), &Settings::default()).unwrap();
    assert!(matches!(writer.page(&many, &[], stop), Err(Error::Cancelled)));
    assert_eq!(asked, 3);
    // Y al escribir las fuentes.
    if let Some(arial) = font("arial.ttf") {
        let mut b = white();
        b.glyphs(&arial, 20.0, BLACK, line(&arial, "Fuentes", 20.0, 8.0, 40.0).0);
        let mut writer = Writer::new(Vec::new(), &Settings::default()).unwrap();
        writer.page(&page(b.finish()), &[], &mut || false).unwrap();
        assert!(matches!(writer.finish(&mut || true), Err(Error::Cancelled)));
    }

    // Una fuente cuya tabla de sitios no dice nada no rompe nada.
    let Some(mut data) = system_font("arial.ttf") else { return };
    let glyphs = line(&Font::from_bytes(data.clone(), 0).unwrap(), "Rota", 20.0, 8.0, 40.0).0;
    let (at, length) = table(&data, b"loca");
    data[at..at + length].fill(0xFF);
    let broken = Font::from_bytes(data, 0).unwrap();
    let mut b = white();
    b.glyphs(&broken, 20.0, BLACK, glyphs);
    open(&pdf(b.finish()).0);
}
