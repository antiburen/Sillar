//! Emoji en PNG (`CBDT`) e ideogramas por idioma en paginas, con las fuentes instaladas en el sistema.

#![forbid(unsafe_code)]
// En Windows las fuentes instaladas son otras.
#![cfg(not(windows))]

mod common;

use common::*;

/// Sin las fuentes, se dice y no se prueba. Por `stderr` directo: `cargo x probar` lista las omitidas.
fn installed(family: &str) -> bool {
    let found = fonts().match_family(family, &Default::default()).is_some();
    if !found {
        let test = std::thread::current().name().unwrap_or("?").to_string();
        let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("OMITIDA {test}: falta {family}\n").as_bytes());
    }
    found
}

/// Los pixeles (rojo, verde, azul) de una caja que cumplen `want`.
fn count(px: &[u8], x: std::ops::Range<u32>, y: std::ops::Range<u32>, want: fn((u8, u8, u8)) -> bool) -> usize {
    x.flat_map(|x| y.clone().map(move |y| (x, y))).filter(|&(x, y)| want(pixel(px, W, x, y))).count()
}

/// El amarillo de la cara de U+1F600, entero y a medias sobre blanco.
fn yellow(c: (u8, u8, u8)) -> bool {
    c.0 > 200 && c.1 > 150 && c.2 < 110
}

fn pale_yellow(c: (u8, u8, u8)) -> bool {
    c.0 > 240 && c.1 > 200 && (110..200).contains(&c.2)
}

#[test]
fn emoji_keep_their_colours_in_text_turned_faded_selected_and_on_a_canvas() {
    if !installed("Noto Color Emoji") {
        return;
    }
    let mut t = Test::scripted();
    let page = |style: &str| format!("<!DOCTYPE html><body style='margin:0;font:80px/100px serif'><div id=e style='width:100px;{style}'>\u{1f600}</div>");
    let shot = |t: &mut Test, style: &str| {
        t.load(&page(style));
        raster(&t.paint(), W, H)
    };
    let plain = count(&shot(&mut t, "color:black"), 0..100, 0..100, yellow);
    assert!(plain > 2000, "{plain}");
    // El color del texto no los tine, tambien con letra inclinada y negrita.
    assert_eq!(count(&shot(&mut t, "color:blue"), 0..100, 0..100, yellow), plain);
    assert!(count(&shot(&mut t, "font-style:italic;font-weight:bold"), 0..150, 0..100, yellow) > 2000);
    let turned = count(&shot(&mut t, "transform:rotate(30deg)"), 0..150, 0..150, yellow);
    assert!(turned.abs_diff(plain) < plain / 5, "{turned} {plain}");
    let scaled = count(&shot(&mut t, "transform:scale(2, 1);transform-origin:0 0"), 0..220, 0..100, yellow);
    assert!(scaled.abs_diff(plain * 2) < plain / 4, "{scaled} {plain}");
    let huge = count(&shot(&mut t, "font-size:600px;line-height:600px;width:800px"), 0..W, 0..H, yellow);
    assert!(huge > plain * 30, "{huge} {plain}");
    // Con la opacidad del color o de la caja, a medias sobre el blanco.
    for style in ["color:rgba(0,0,0,.5)", "opacity:.5"] {
        let px = shot(&mut t, style);
        assert_eq!(count(&px, 0..100, 0..100, yellow), 0, "{style}");
        assert!(count(&px, 0..100, 0..100, pale_yellow) > 2000, "{style}");
    }
    let shadow = shot(&mut t, "text-shadow:120px 0 blue");
    assert_eq!(count(&shadow, 0..100, 0..100, yellow), plain);
    assert!(count(&shadow, 120..220, 0..100, |c| c != (255, 255, 255)) > 2000);

    t.load(&page("color:black"));
    t.js("getSelection().selectAllChildren(document.getElementById('e')); 0");
    let selected = raster(&t.paint(), W, H);
    assert!(count(&selected, 0..100, 0..100, yellow) > 2000);

    t.load("<!DOCTYPE html><body style='margin:0'><canvas width=200 height=100></canvas>");
    t.js("const c = document.querySelector('canvas').getContext('2d'); c.font = '80px serif'; c.fillText('\\u{1f600}', 0, 80); \
          c.translate(150, 50); c.rotate(1); c.fillStyle = 'red'; c.fillText('\\u{1f600}', -40, 30); 0");
    let px = raster(&t.paint(), W, H);
    assert!(count(&px, 0..100, 0..100, yellow) > 2000);
    assert!(count(&px, 100..200, 0..100, yellow) > 1000);
}

#[test]
fn ideographs_follow_the_lang_of_the_element() {
    if !installed("Noto Sans CJK JP") {
        return;
    }
    let mut t = Test::new();
    let mut shot = |lang: &str| {
        // «直» se dibuja distinto en japones, chino simplificado y tradicional.
        t.load(&format!("<!DOCTYPE html><body style='margin:0;font:64px/80px sans-serif'><div lang='{lang}'>\u{76f4}\u{8aa4}\u{9aa8}</div>"));
        raster(&t.paint(), W, H)
    };
    let (ja, sc, tc) = (shot("ja"), shot("zh-CN"), shot("zh-TW"));
    assert!(ja != sc && ja != tc && sc != tc);
    assert!(shot("ja-JP") == ja && shot("zh-Hans") == sc && shot("zh-Hant") == tc);
    assert!(count(&ja, 0..200, 0..80, |c| c.0 < 100) > 500);
}
