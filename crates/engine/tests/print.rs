//! Paginacion para imprimir: que papel sale, donde se corta y que se pinta en cada hoja.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::{PageBox, PrintError, PrintSetup, PrintedPage};
use std::path::{Path, PathBuf};

const WHITE: (u8, u8, u8) = (255, 255, 255);
const RED: (u8, u8, u8) = (255, 0, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);
const GREEN: (u8, u8, u8) = (0, 128, 0);

/// Un papel de 200×300 con margenes de 10: caben 180×280.
fn setup() -> PrintSetup {
    PrintSetup { paper: PageBox { width: 200.0, height: 300.0, margin: [10.0; 4] }, scale: 1.0, backgrounds: true }
}

fn print(t: &mut Test) -> Vec<PrintedPage> {
    t.page.print(&mut t.host, &setup(), &mut || false).expect("se pagina")
}

fn pages(body: &str) -> Vec<PrintedPage> {
    let mut t = Test::sized(400, 300, 1.0);
    t.load(&format!("<!DOCTYPE html><body style='margin:0'>{body}"));
    print(&mut t)
}

fn pixels(page: &PrintedPage) -> (Vec<u8>, u32) {
    let (w, h) = (page.paper.width.round() as u32, page.paper.height.round() as u32);
    (raster(&page.list, w, h), w)
}

/// El color a `y` px del margen de arriba, en medio de la hoja.
fn at(page: &PrintedPage, y: u32) -> (u8, u8, u8) {
    let (px, w) = pixels(page);
    pixel(&px, w, 100, y + 10)
}

/// Cuantos tramos de texto lleva cada hoja.
fn texts(pages: &[PrintedPage]) -> Vec<usize> {
    pages.iter().map(|p| glyph_runs(&p.list)).collect()
}

fn block(height: u32, color: &str, more: &str) -> String {
    format!("<div style='height:{height}px;background:{color};{more}'></div>")
}

#[test]
fn what_does_not_fit_continues_on_the_next_sheet() {
    let p = pages(&[block(200, "red", ""), block(200, "blue", "")].concat());
    assert_eq!(p.len(), 2);
    assert_eq!([at(&p[0], 100), at(&p[0], 250)], [RED, BLUE]);
    assert_eq!([at(&p[1], 50), at(&p[1], 200)], [BLUE, WHITE]);
    // El margen del papel queda en blanco.
    let (px, w) = pixels(&p[0]);
    assert_eq!([pixel(&px, w, 100, 5), pixel(&px, w, 5, 100), pixel(&px, w, 100, 295)], [WHITE; 3]);
}

#[test]
fn breaks_are_forced_and_avoided() {
    // `break-inside: avoid` pasa entero a la hoja siguiente.
    let p = pages(&[block(200, "red", ""), block(200, "blue", "break-inside:avoid")].concat());
    assert_eq!(p.len(), 2);
    assert_eq!([at(&p[0], 250), at(&p[1], 10), at(&p[1], 210)], [WHITE, BLUE, WHITE]);
    // Uno mas alto que la hoja se parte igualmente.
    let p = pages(&block(600, "red", "break-inside:avoid"));
    assert_eq!(p.len(), 3);
    assert_eq!([at(&p[0], 279), at(&p[2], 20), at(&p[2], 60)], [RED, RED, WHITE]);
    // Saltos obligados, tambien con los nombres antiguos; el del final no saca una hoja en blanco.
    let p = pages(&[block(50, "red", "break-after:page"), block(50, "blue", ""), block(50, "green", "page-break-before:always;break-after:page")].concat());
    assert_eq!(p.len(), 3);
    assert_eq!([at(&p[0], 25), at(&p[0], 75), at(&p[1], 25), at(&p[2], 25)], [RED, WHITE, BLUE, GREEN]);
    // `break-before: avoid` se lleva consigo el final de la anterior.
    let p = pages(&[block(150, "red", ""), block(100, "blue", ""), block(100, "green", "break-before:avoid;break-inside:avoid")].concat());
    assert_eq!([at(&p[0], 200), at(&p[1], 50), at(&p[1], 150)], [WHITE, BLUE, GREEN]);
    // Una caja vacia tras un salto obligado tiene su hoja; el margen de lo ultimo no saca otra.
    assert_eq!(pages(&[block(50, "red", "break-after:page"), "<div></div>".into()].concat()).len(), 2);
    assert_eq!(pages(&block(270, "red", "margin-bottom:50px")).len(), 1);
    // El margen de lo sacado del flujo no mueve el corte.
    let p = pages(&[block(10, "red", "position:absolute;top:280px;margin-top:40px;width:100%"), block(600, "blue", "")].concat());
    assert_eq!([at(&p[1], 2), at(&p[1], 45)], [BLUE, RED]);
    // El margen que cae en el corte no pasa a la hoja siguiente.
    let p = pages(&[block(200, "red", ""), block(100, "blue", "margin-top:100px")].concat());
    assert_eq!(p.len(), 2);
    assert_eq!(at(&p[1], 2), BLUE);
}

#[test]
fn lines_are_not_cut_and_keep_orphans_and_widows() {
    let lines = |n: usize, more: &str| {
        let p = pages(&format!("<div style='font:10px/20px monospace;{more}'>{}</div>", "x<br>".repeat(n)));
        texts(&p)
    };
    // Caben 14 por hoja; con dos viudas, de 15 pasan dos.
    assert_eq!(lines(14, ""), [14]);
    assert_eq!(lines(15, ""), [13, 2]);
    assert_eq!(lines(16, "widows:5"), [11, 5]);
    // Con menos de los huerfanos en lo que queda de hoja, el parrafo empieza en la siguiente.
    let p = pages(&format!("{}<div style='font:10px/20px monospace;orphans:3'>{}</div>", block(240, "red", ""), "x<br>".repeat(5)));
    assert_eq!(texts(&p), [0, 5]);
}

#[test]
fn page_rules_choose_the_paper() {
    let paper = |css: &str| {
        let p = pages(&format!("<style>{css}</style>x"));
        (p[0].paper.width.round(), p[0].paper.height.round(), p[0].paper.margin.map(f32::round))
    };
    assert_eq!(paper(""), (200.0, 300.0, [10.0; 4]));
    assert_eq!(paper("@page { size: 400px 500px; margin: 20px }"), (400.0, 500.0, [20.0; 4]));
    assert_eq!(paper("@page { size: A4 landscape; margin: 0 }"), (1123.0, 794.0, [0.0; 4]));
    assert_eq!(paper("@page { size: letter }"), (816.0, 1056.0, [10.0; 4]));
    assert_eq!(paper("@page { size: landscape; margin-left: 30px }"), (300.0, 200.0, [10.0, 10.0, 10.0, 30.0]));
    // Los porcentajes, del ancho a los lados y del alto arriba y abajo; `em`, el de la raiz.
    assert_eq!(paper("@page { margin: 5% }"), (200.0, 300.0, [15.0, 10.0, 15.0, 10.0]));
    assert_eq!(paper("html { font-size: 10px } @page { size: 30em 40em; margin: 2em }"), (300.0, 400.0, [20.0; 4]));
    assert_eq!(paper("@media screen { @page { size: 50px } } @media print { @page { size: 100px } }"), (100.0, 100.0, [10.0; 4]));
    // `width` y `height` son los de dentro de los margenes.
    assert_eq!(paper("@page { width: 100px; height: 150px; margin: 20px }"), (140.0, 190.0, [20.0; 4]));
    // Leyendo de derecha a izquierda la primera hoja es de la izquierda.
    let sides = "@page :left { margin-left: 30px } @page :right { margin-left: 50px }";
    assert_eq!(paper(sides).2[3], 50.0);
    assert_eq!(paper(&format!("html {{ direction: rtl }} {sides}")).2[3], 30.0);
    // Valores que no dicen nada no cambian el papel.
    assert_eq!(paper("@page { size: -5px; margin: 500px }"), (200.0, 300.0, [0.0; 4]));
    assert_eq!(paper("@page { size: what }"), (200.0, 300.0, [10.0; 4]));
    // Con `!important` valen igual, y pesan mas que una regla mas precisa sin el.
    assert_eq!(paper("@page { size: 400px 500px !important; margin: 20px !important }"), (400.0, 500.0, [20.0; 4]));
    let first = "@page :first { size: 100px; margin-left: 50px } @page { size: 200px ! IMPORTANT; margin-left: 30px !important }";
    assert_eq!(paper(first), (200.0, 200.0, [10.0, 10.0, 10.0, 30.0]));
    assert_eq!(paper("@page { size: 150px !important; size: 100px }"), (150.0, 150.0, [10.0; 4]));

    // La primera hoja puede tener otros margenes, y las consultas de medios son las del papel.
    let p = pages(&format!(
        "<style>@page :first {{ margin-top: 100px }} @media print {{ i {{ display: none }} }} @media screen {{ b {{ display: none }} }}</style><i>{}</i><b>{}</b>",
        block(900, "green", ""),
        block(400, "red", "")
    ));
    assert_eq!(p.iter().map(|p| p.paper.margin[0]).collect::<Vec<_>>(), [100.0, 10.0]);
    let (px, w) = pixels(&p[0]);
    assert_eq!([pixel(&px, w, 100, 50), pixel(&px, w, 100, 110)], [WHITE, RED]);
    assert_eq!([at(&p[1], 200), at(&p[1], 220)], [RED, WHITE]);
}

#[test]
fn what_is_fixed_goes_on_every_sheet() {
    let fixed = "<div style='position:fixed;left:0;bottom:0;width:100%;height:20px;background:blue'></div>";
    let p = pages(&[block(700, "red", ""), fixed.into()].concat());
    assert_eq!(p.len(), 3);
    for page in &p {
        assert_eq!(at(page, 270), BLUE);
    }
    assert_eq!([at(&p[0], 100), at(&p[1], 100), at(&p[2], 100)], [RED, RED, RED]);
}

#[test]
fn the_page_is_told_before_and_after() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body style='margin:0'><div id=d></div><script>
        const log = [];
        onbeforeprint = e => { log.push(e.type); d.style.cssText = 'height:600px;background:green'; };
        addEventListener('afterprint', e => { log.push(e.type); d.style.cssText = ''; });
        </script>",
    );
    let p = print(&mut t);
    assert_eq!(p.len(), 3);
    assert_eq!(at(&p[1], 10), GREEN);
    assert_eq!(t.js("log.join() + '|' + d.offsetHeight"), "beforeprint,afterprint|0");
}

/// La foto de un marco en blanco se agranda lo mismo que la hoja; el de otro documento sale
/// vacio, con su hueco y su borde.
#[test]
fn frames_keep_their_box_on_paper() {
    let mut t = Test::scripted();
    // El marco de otro origen no acaba nunca de cargar en el arnes: no se le espera.
    t.load_pending(
        "<!DOCTYPE html><body style='margin:0'><iframe id=f style='border:0;width:100px;height:50px;display:block'></iframe>
        <iframe src='https://other.test/' style='border:5px solid blue;width:90px;height:40px;display:block'></iframe>
        <script>f.contentDocument.body.style.background = 'red'</script>",
    );
    t.paint();
    let setup = PrintSetup { scale: 2.0, ..setup() };
    let p = t.page.print(&mut t.host, &setup, &mut || false).expect("se pagina");
    let px = raster(&p[0].list, 400, 600);
    assert_eq!([pixel(&px, 400, 210, 110), pixel(&px, 400, 230, 70)], [RED, WHITE]);
    // El segundo: 100×50 con su borde, debajo del primero.
    assert_eq!([pixel(&px, 400, 25, 170), pixel(&px, 400, 110, 170), pixel(&px, 400, 110, 225)], [BLUE, WHITE, WHITE]);
}

#[test]
fn a_long_document_can_be_cancelled_and_has_a_limit() {
    let sheets = |n: usize| {
        let mut t = Test::sized(400, 300, 1.0);
        t.load(&format!("<!DOCTYPE html>{}", "<p style='break-after:page'>x</p>".repeat(n)));
        t
    };
    let mut t = sheets(1000);
    // Se pregunta antes de calcular, despues y antes de cada hoja.
    let mut asked = 0;
    let stop = &mut || {
        asked += 1;
        asked == 10
    };
    assert_eq!(t.page.print(&mut t.host, &setup(), stop).unwrap_err(), PrintError::Cancelled);
    assert_eq!(asked, 10);
    assert_eq!(print(&mut t).len(), 1000);

    let mut t = sheets(1001);
    assert_eq!(t.page.print(&mut t.host, &setup(), &mut || false).unwrap_err(), PrintError::TooLarge);
}

#[test]
fn a_long_chain_of_overlapping_boxes_is_cut_once() {
    // Cada caja pisa a las siguientes: no hay corte limpio y la hoja se corta donde acaba.
    let body = "<b></b>".repeat(50_000);
    let p = pages(&format!(
        "<style>@page {{ size: 200px 12000px; margin: 0 }} b {{ display: block; height: 1.5px; margin-bottom: -1.25px; break-inside: avoid }}</style>{body}"
    ));
    assert_eq!(p.len(), 2);
}

#[test]
fn documents_past_the_limits_are_refused() {
    // Nodos: ni siquiera se calculan.
    let mut t = Test::sized(400, 300, 1.0);
    t.load(&format!("<!DOCTYPE html><div style='display:none'>{}</div>", "<b></b>".repeat(200_000)));
    let mut asked = 0;
    let stop = &mut || {
        asked += 1;
        false
    };
    assert_eq!(t.page.print(&mut t.host, &setup(), stop).unwrap_err(), PrintError::TooLarge);
    assert_eq!(asked, 1);

    // Memoria: un trazo enorme fijo se repite en cada hoja, hasta pasar de 256 MiB de ordenes.
    let sheets = |n: usize| {
        let path = format!("M0 0{}", " l1 1 l1 -1".repeat(100_000));
        let mut t = Test::sized(400, 300, 1.0);
        t.load(&format!(
            "<!DOCTYPE html><svg style='position:fixed;top:0' width='100' height='100'><path d='{path}' fill='none' stroke='red'/></svg>{}",
            "<p style='break-after:page'>x</p>".repeat(n)
        ));
        t
    };
    let mut t = sheets(2);
    let one = print(&mut t)[0].list.bytes();
    assert!(one > 1 << 20, "{one}");
    let mut t = sheets((256 << 20) / one + 2);
    assert_eq!(t.page.print(&mut t.host, &setup(), &mut || false).unwrap_err(), PrintError::TooLarge);
}

const WPT: &str = "http://web-platform.test";

/// Las hojas de un archivo de WPT sobre su papel de 5×3 pulgadas con margenes de media.
fn wpt_pages(root: &Path, url_path: &str) -> Option<Vec<(Vec<u8>, u32)>> {
    let body = match url_path {
        "about:blank" => Vec::new(),
        _ => std::fs::read(root.join(url_path.trim_start_matches('/'))).ok()?,
    };
    let mut t = Test::scripted();
    t.host.disk = Some((WPT.into(), root.to_path_buf()));
    let url = format!("{WPT}{url_path}");
    let kind = if url_path.ends_with(".xht") || url_path.ends_with(".xhtml") { "application/xhtml+xml" } else { "text/html; charset=utf-8" };
    t.host.doc_url.clone_from(&url);
    let script = t.script.clone();
    t.page.load_document(&mut t.host, &head(&url, kind), script);
    t.page.document_data(&mut t.host, &body);
    t.page.document_end(&mut t.host, false);
    // Hasta que no pida nada mas y no diga `reftest-wait`, con un tope: algunas nunca paran.
    for turn in 0..200 {
        let served = t.serve();
        t.tick(20);
        t.paint();
        if turn > 4 && served == 0 && t.page.idle() && t.js("document.documentElement?.classList.contains('reftest-wait')") != "true" {
            break;
        }
    }
    let setup = PrintSetup { paper: PageBox { width: 480.0, height: 288.0, margin: [48.0; 4] }, scale: 1.0, backgrounds: true };
    let pages = t.page.print(&mut t.host, &setup, &mut || false).ok()?;
    Some(pages.iter().map(pixels).collect())
}

/// `1-2,4`, `3-`.
fn in_ranges(ranges: &str, page: usize) -> bool {
    ranges.split(',').any(|r| {
        let (from, to) = r.split_once('-').unwrap_or((r, r));
        from.trim().parse().map_or(true, |n: usize| page >= n) && to.trim().parse().map_or(true, |n: usize| page <= n)
    })
}

/// Los archivos `-print` de una carpeta.
fn printed_tests(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            printed_tests(&path, out);
        } else if path.file_stem().is_some_and(|s| s.to_string_lossy().ends_with("-print")) {
            out.push(path);
        }
    }
}

/// Lo que no se ha podido probar se dice (sin la captura de `cargo test`): asi se ve en el registro.
fn omitida(motivo: impl std::fmt::Display) {
    let prueba = std::thread::current().name().unwrap_or("?").to_string();
    let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("OMITIDA {prueba}: {motivo}\n").as_bytes());
}

/// Los reftests de impresion de una copia local de WPT (`SILLAR_WPT_DIR`; sin ella se omite).
/// Carpetas en `SILLAR_WPT_DIRS`, separadas por comas. Con `SILLAR_WPT_VERBOSE` dice los que fallan.
#[test]
fn wpt_print_reftests() {
    let Ok(root) = std::env::var("SILLAR_WPT_DIR") else {
        return omitida("sin SILLAR_WPT_DIR");
    };
    let root = Path::new(&root);
    let dirs = std::env::var("SILLAR_WPT_DIRS").unwrap_or_else(|_| "css/css-break,css/css-page,css/printing".into());
    for dir in dirs.split(',') {
        let mut files = Vec::new();
        printed_tests(&root.join(dir), &mut files);
        files.sort();
        let (mut passed, mut total) = (0, 0);
        for file in files {
            let url = format!("/{}", file.strip_prefix(root).unwrap_or(&file).to_string_lossy().replace('\\', "/"));
            let source = std::fs::read_to_string(&file).unwrap_or_default();
            // `<link rel=match href=...>`: con que se compara y si tiene que ser igual.
            let Some((same, href)) = source.split('<').filter(|tag| tag.starts_with("link")).find_map(|tag| {
                let same = !tag.contains("mismatch");
                let after = tag.split_once("href=")?.1.trim_start_matches(['"', '\'']);
                let href = after.split(['"', '\'', ' ', '>']).next()?;
                (tag.contains("\"match\"") || tag.contains("=match") || !same).then(|| (same, href.to_string()))
            }) else {
                continue;
            };
            let other = if href.starts_with('/') || href == "about:blank" { href } else { format!("{}/{href}", url.rsplit_once('/').map_or("", |u| u.0)) };
            total += 1;
            // `reftest-pages` dice que hojas de la prueba se comparan, como en wptrunner.
            let ranges = source.split_once("reftest-pages").and_then(|s| s.1.split_once("content=\"")).and_then(|s| s.1.split_once('"'));
            let ran = std::panic::catch_unwind(|| {
                let mut a = wpt_pages(root, &url)?;
                if let Some((ranges, _)) = ranges {
                    a = a.into_iter().enumerate().filter(|p| in_ranges(ranges, p.0 + 1)).map(|p| p.1).collect();
                }
                Some((a, wpt_pages(root, &other)?))
            });
            let pages = ran.ok().flatten();
            if pages.as_ref().is_some_and(|(a, b)| (a == b) == same) {
                passed += 1;
            } else if std::env::var_os("SILLAR_WPT_VERBOSE").is_some() {
                println!("FALLA {url} {:?}", pages.map(|(a, b)| (a.len(), b.len())));
            }
        }
        println!("{dir}: {passed}/{total}");
    }
}

#[test]
fn without_background_graphics_only_exact_keeps_its_fill() {
    let mut t = Test::sized(400, 300, 1.0);
    let exact = block(50, "blue", "-webkit-print-color-adjust:exact");
    t.load(&format!("<!DOCTYPE html><body style='margin:0;background:green'>{}{exact}", block(50, "red", "")));
    let p = t.page.print(&mut t.host, &PrintSetup { backgrounds: false, ..setup() }, &mut || false).expect("se pagina");
    assert_eq!([at(&p[0], 25), at(&p[0], 75), at(&p[0], 200)], [WHITE, BLUE, WHITE]);
    // La pantalla no cambia y con graficos de fondo sale todo.
    let p = print(&mut t);
    assert_eq!([at(&p[0], 25), at(&p[0], 75), at(&p[0], 200)], [RED, BLUE, GREEN]);
}

/// `window.print()` pedido al cargar: tras `load`, `beforeprint`, las hojas con lo que cambio y
/// `afterprint`; la pantalla sigue como estaba.
#[test]
fn window_print_paginates_between_its_events() {
    let mut t = Test::scripted();
    t.services.borrow_mut().print_answers.push_back(Some(setup()));
    t.load(
        "<!DOCTYPE html><title>Recibo</title><body style='margin:0'><div id=a style='height:50px;background:red'></div><script>
        const a = document.getElementById('a');
        onbeforeprint = () => { console.log('antes'); a.style.background = 'blue'; print() };
        onafterprint = () => { console.log('despues'); a.style.background = 'red' };
        print();
        console.log('sigue');
        </script>",
    );
    assert_eq!(t.logs(), ["sigue", "antes", "despues"]);
    let services = t.services.borrow();
    // El de dentro de `beforeprint` no abre otro.
    assert_eq!(services.dialogs, ["print"]);
    let (pages, title) = &services.printed[0];
    assert_eq!(title, "Recibo");
    assert_eq!(at(&pages.as_ref().expect("se pagina")[0], 20), BLUE);
    drop(services);
    assert_eq!(t.js("getComputedStyle(document.getElementById('a')).backgroundColor"), "rgb(255, 0, 0)");
}

/// Sin atender (otra pestana, marco aislado...) la pagina no se entera; cancelado, hay sucesos y
/// no hay hojas. Un documento abierto con `document.write` espera a su `load`.
#[test]
fn window_print_refused_or_cancelled() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script>let log = []; onbeforeprint = () => log.push('antes'); onafterprint = () => log.push('despues')</script>");
    assert_eq!(t.js("print(); log.join()"), "");
    t.services.borrow_mut().print_answers.push_back(None);
    assert_eq!(t.js("print(); log.join()"), "antes,despues");
    t.js("document.open(); document.write('<p>x'); print()");
    assert_eq!(t.services.borrow().dialogs.len(), 2);
    t.js("document.close()");
    t.settle();
    assert_eq!(t.services.borrow().dialogs, ["print", "print", "print"]);
    assert!(t.services.borrow().printed.is_empty());
}

/// El marco en blanco escrito con `document.write` (asi imprimen muchas paginas) imprime lo suyo;
/// uno aislado sin `allow-modals`, nada.
#[test]
fn window_print_of_a_written_frame_prints_the_frame() {
    let mut t = Test::scripted();
    t.services.borrow_mut().print_answers.push_back(Some(setup()));
    // Sin esperar a la carga: acaba cuando el anfitrion diga que los marcos ya estan.
    t.load_pending(
        "<!DOCTYPE html><body style='background:red'><iframe id=f style='width:0;height:0;border:0'></iframe><iframe id=s sandbox=allow-same-origin></iframe>",
    );
    // El anfitrion dice que los marcos ya estan.
    for frame in t.host.frame_loads.iter().map(|f| f.0).collect::<Vec<_>>() {
        t.page.frame_loaded(&mut t.host, frame);
    }
    t.settle();
    t.js("const w = f.contentWindow; w.document.open(); \
         w.document.write('<title>Copia</title><body style=\"margin:0\"><div style=\"height:50px;background:blue\"></div>'); \
         w.document.close(); w.print()");
    t.settle();
    t.js("s.contentWindow.print()");
    let services = t.services.borrow();
    assert_eq!(services.dialogs, ["print"]);
    let (pages, title) = &services.printed[0];
    assert_eq!(title, "Copia");
    assert_eq!(at(&pages.as_ref().expect("se pagina")[0], 20), BLUE);
}

/// Los sucesos llegan tambien a los marcos en blanco, con el dialogo del navegador y con el de la
/// pagina; dentro de ellos no se abre otro, ni lo abre un marco ya retirado. Pedido en `load`, la
/// impresion espera a `pageshow`.
#[test]
fn print_events_reach_blank_frames() {
    let mut t = Test::scripted();
    t.services.borrow_mut().print_answers.push_back(None);
    t.load_pending(
        "<!DOCTYPE html><iframe id=f></iframe><script>
        const hook = (w, n) => { w.onbeforeprint = () => console.log(n + ' antes'); w.onafterprint = () => console.log(n + ' despues') };
        hook(window, 'arriba');
        hook(f.contentWindow, 'marco');
        onload = () => { console.log('load'); print(); console.log('fin de load') };
        onpageshow = () => console.log('pageshow');
        </script>",
    );
    for frame in t.host.frame_loads.iter().map(|f| f.0).collect::<Vec<_>>() {
        t.page.frame_loaded(&mut t.host, frame);
    }
    t.settle();
    let events = ["arriba antes", "marco antes", "arriba despues", "marco despues"];
    assert_eq!(t.logs()[..3], ["load", "fin de load", "pageshow"]);
    assert_eq!(t.logs()[3..], events);
    let before = t.logs().len();
    print(&mut t);
    assert_eq!(t.logs()[before..], events);
    t.services.borrow_mut().print_answers.push_back(None);
    t.js("onbeforeprint = () => { f.contentWindow.print(); print() }; print()");
    t.js("const w = f.contentWindow; f.remove(); w.print()");
    assert_eq!(t.services.borrow().dialogs, ["print", "print"]);
    // Un marco que se retira en su `beforeprint` no deja el PDF a medias: se dice que no lo hay.
    t.services.borrow_mut().print_answers.push_back(Some(setup()));
    t.js("onbeforeprint = null; const g = document.body.appendChild(document.createElement('iframe')); \
          g.contentWindow.onbeforeprint = () => g.remove(); g.contentWindow.print()");
    assert!(matches!(t.services.borrow().printed[..], [(Err(PrintError::Unavailable), _)]));
}
