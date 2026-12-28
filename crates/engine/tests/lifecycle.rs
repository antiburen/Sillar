//! Ciclo de vida: analisis incremental, hojas de estilo, recursos y estado de carga.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;
use sillar_gfx::Color;

const RED: Color = Color::rgb(255, 0, 0);
const GREEN: Color = Color::rgb(0, 128, 0);

#[test]
fn title_and_states() {
    let mut t = Test::new();
    t.load("<!DOCTYPE html><title> Hola \n mundo </title><p id=p>texto");
    assert_eq!(t.host.titles, ["Hola mundo"]);
    assert_eq!(t.host.states.first(), Some(&LoadState::Started));
    assert_eq!(t.host.states.last(), Some(&LoadState::Complete));
    assert!(glyph_runs(&t.paint()) > 0);
    assert_eq!(t.rect("p")[0], 8.0);
}

#[test]
fn stylesheet_blocks_first_paint_and_keeps_document_order() {
    let mut t = Test::new();
    t.resource("https://example.test/dir/a.css", "text/css", "#p{background:red;color:blue}");
    t.page.load_document(&mut t.host, &head("https://example.test/dir/page.html", "text/html; charset=utf-8"), None);
    t.page.document_data(&mut t.host, b"<!DOCTYPE html><link rel=stylesheet href=a.css><style>#p{color:green}</style><p id=p>texto");
    // Sin la hoja no se pinta nada del documento.
    let blank = t.paint();
    assert!(blank.items.is_empty());
    let r = &t.host.requests[0].1;
    assert_eq!(
        (r.url.as_str(), r.destination, r.mode, r.credentials),
        ("https://example.test/dir/a.css", Destination::Style, RequestMode::NoCors, Credentials::Include)
    );
    // Con el documento aun sin terminar, la hoja llega y ya se puede pintar.
    t.serve();
    let list = t.paint();
    assert!(has_fill(&list, RED) && glyph_runs(&list) > 0);
    // La hoja enlazada va antes que el <style>, aunque llegara despues.
    assert_eq!(t.style("p", "color"), "rgb(0, 128, 0)");
    t.page.document_end(&mut t.host, false);
    t.settle();
    assert_eq!(t.host.states.last(), Some(&LoadState::Complete));
}

/// Un documento nuevo no se pinta hasta salir del `<head>` con sus hojas cargadas: antes, un
/// fotograma vacio (el documento sin datos aun) contaba como primer pintado y lo que llegaba
/// despues se pintaba sin estilos mientras sus hojas seguian en camino.
#[test]
fn first_paint_waits_for_head_sheets_even_if_data_comes_late() {
    let mut t = Test::composited();
    t.resource("https://example.test/dir/a.css", "text/css", "#p{background:red}");
    t.page.load_document(&mut t.host, &head("https://example.test/dir/page.html", "text/html; charset=utf-8"), None);
    // Aun sin datos (red lenta o renderer ocupado): nada que pintar, se sigue viendo lo anterior.
    assert!(t.page.commit(&mut t.host).is_none());
    t.page.document_data(&mut t.host, b"<!DOCTYPE html><html><head><title>t</title>");
    assert!(t.page.commit(&mut t.host).is_none());
    t.page.document_data(&mut t.host, b"<link rel=stylesheet href=a.css></head><body><p id=p>texto");
    assert!(t.page.commit(&mut t.host).is_none(), "sin su hoja no se pinta");
    t.serve();
    let c = t.page.commit(&mut t.host).expect("con la hoja ya se pinta");
    assert!(has_fill(&c.frame.expect("fotograma").list, RED));
    // Un documento sin cuerpo tambien se pinta al terminar.
    let mut t = Test::composited();
    t.page.load_document(&mut t.host, &head("https://example.test/v", "text/html; charset=utf-8"), None);
    t.page.document_data(&mut t.host, b"<title>vacio</title>");
    assert!(t.page.commit(&mut t.host).is_none());
    t.page.document_end(&mut t.host, false);
    assert!(t.page.commit(&mut t.host).is_some());
    // Con una hoja que no llega, el tope de 5 s.
    let mut t = Test::composited();
    t.page.load_document(&mut t.host, &head("https://example.test/l", "text/html; charset=utf-8"), None);
    t.page.document_data(&mut t.host, b"<link rel=stylesheet href=lenta.css><p>x");
    t.tick(4000);
    assert!(t.page.commit(&mut t.host).is_none());
    t.tick(1100);
    assert!(t.page.commit(&mut t.host).is_some());
}

#[test]
fn chunked_parsing_gives_the_same_layout() {
    let html = "<!DOCTYPE html><style>.b{margin:3px;padding:2px;border:1px solid}</style><body><div class=b id=a>uno <b>dos</b> tres<p id=p>parrafo largo que sigue y sigue con mas texto para ocupar varias lineas en una caja estrecha, y todavia un poco mas de texto.</p></div><ul><li id=l>elemento</ul><table><tr><td id=c>celda<td>otra</table><div id=z>final</div>";
    let mut whole = Test::new();
    whole.load(html);
    for size in [1, 7, 64] {
        let mut t = Test::new();
        t.page.load_document(&mut t.host, &head("https://example.test/", "text/html; charset=utf-8"), None);
        for c in html.as_bytes().chunks(size) {
            t.page.document_data(&mut t.host, c);
            // Pintar entre trozos obliga a colocar el documento a medias.
            t.paint();
        }
        t.page.document_end(&mut t.host, false);
        t.settle();
        for id in ["a", "p", "l", "c", "z"] {
            assert_eq!(t.rect(id), whole.rect(id), "#{id} con trozos de {size}");
        }
        assert_eq!(glyph_runs(&t.paint()), glyph_runs(&whole.paint()), "trozos de {size}");
    }
}

#[test]
fn imports_base_and_data_urls() {
    let mut t = Test::new();
    t.resource("https://cdn.test/css/a.css", "text/css", "@import 'b.css'; @import url(no.css) print; #p{color:red}");
    t.resource("https://cdn.test/css/no.css", "text/css", "#r{color:blue}");
    t.resource("https://cdn.test/css/b.css", "text/css", "#q{background:url(../img/x.png) green}");
    t.resource("https://cdn.test/img/x.png", "image/png", png(4, 4, [0, 0, 255, 255]));
    t.load(
        "<!DOCTYPE html><base href='https://cdn.test/css/'><link rel=stylesheet href=a.css>
         <link rel=stylesheet href='data:text/css,%23r{color:rgb(1,2,3)}'><link rel=stylesheet media=print href=print.css>
         <p id=p>a<p id=q>b<p id=r>c",
    );
    assert_eq!(t.style("p", "color"), "rgb(255, 0, 0)");
    assert_eq!(t.style("r", "color"), "rgb(1, 2, 3)");
    // Lo de impresion se pide igual, como en Chrome, aunque no se aplique; las URL de una hoja son
    // relativas a ella, y las `data:` no salen de la maquina.
    let urls = ["a.css", "print.css", "b.css", "no.css"].map(|n| format!("https://cdn.test/css/{n}"));
    assert_eq!(t.urls()[..4], urls);
    assert_eq!(t.urls()[4..], ["https://cdn.test/img/x.png"]);
    let list = t.paint();
    assert!(has_fill(&list, GREEN) && images(&list) > 0);
}

#[test]
fn stylesheet_type_and_integrity_are_checked() {
    let mut t = Test::new();
    t.resource("https://example.test/dir/a.css", "text/html", "#p{color:red}");
    t.resource("https://example.test/dir/b.css", "text/css", "#p{background:red}");
    t.resource("https://example.test/dir/c.css", "text/css", "#p{border:1px solid red}");
    // El resumen de mentira son cuatro bytes con la longitud: "GBgYGA==" vale para 24 bytes.
    t.load("<!DOCTYPE html><link rel=stylesheet href=a.css><link rel=stylesheet href=b.css integrity='sha256-AAAA'><link rel=stylesheet href=c.css integrity='sha256-GBgYGA=='><p id=p>x");
    assert_eq!(t.style("p", "color"), "rgb(0, 0, 0)");
    assert_eq!(t.style("p", "background-color"), "rgba(0, 0, 0, 0)");
    assert_eq!(t.style("p", "border-top-width"), "1px");
    assert_eq!(t.host.warnings.len(), 1);
}

#[test]
fn charset_from_header_and_late_meta() {
    let mut t = Test::new();
    t.load_as("https://example.test/", "text/html; charset=windows-1252", b"<title>a\xf1o</title>");
    assert_eq!(t.host.titles, ["a\u{f1}o"]);
    // Un <meta> mas alla de lo que se examina al principio obliga a empezar de nuevo.
    let mut body = b"<!DOCTYPE html><!--".to_vec();
    body.extend(std::iter::repeat_n(b'x', 3000));
    body.extend_from_slice(b"--><p>\xe1</p><meta charset=iso-8859-5><title>\xd0\xd1</title>");
    let mut t = Test::new();
    t.load_as("https://example.test/", "text/html", &body);
    assert_eq!(t.host.titles.last().map(String::as_str), Some("\u{430}\u{431}"));
}

#[test]
fn meta_refresh_and_noscript() {
    let mut t = Test::new();
    t.load("<!DOCTYPE html><meta http-equiv=refresh content='2; url=/otra'><noscript><p id=n>sin scripts</p></noscript><script>document.write('<p id=s>')</script>");
    // Sin scripts, <noscript> se muestra y el script no se ejecuta.
    assert!(t.rect("n")[3] > 0.0);
    assert!(t.page.document().unwrap().element_by_id("s").is_none());
    t.tick(1000);
    assert!(t.host.navigations.is_empty());
    t.tick(1500);
    let n = &t.host.navigations[0];
    assert_eq!((n.url.as_str(), n.user_gesture, n.replace), ("https://example.test/otra", false, true));
}

#[test]
fn favicon_is_decoded_and_small() {
    let mut t = Test::new();
    t.resource("https://example.test/i.png", "image/png", png(100, 50, [9, 9, 9, 255]));
    t.load("<link rel='shortcut icon' href=/otro.png><link rel=icon href=/i.png>");
    assert_eq!(t.host.favicons, [(32, 16)]);
    // Entre iguales se pide solo el ultimo (HTML), y nunca /favicon.ico por iniciativa propia.
    assert_eq!(t.urls(), ["https://example.test/i.png"]);
}

#[test]
fn the_favicon_is_the_best_of_those_declared_and_the_next_if_it_fails() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8'><rect width='8' height='8' fill='#f00'/></svg>";
    let ask = |head: &str| {
        let mut t = Test::new();
        t.resource("https://example.test/i.svg", "image/svg+xml", svg);
        for name in ["a", "b", "c"] {
            t.resource(&format!("https://example.test/{name}.png"), "image/png", png(32, 32, [0, 0, 255, 255]));
        }
        t.load(head);
        (t.urls().iter().map(|u| u.to_string()).collect::<Vec<_>>(), t.host.favicons.len())
    };
    let url = |n: &str| format!("https://example.test/{n}");
    // Como la de un generador de sitios: un `.ico` y un SVG con `sizes=any`.
    let (urls, n) = ask("<link rel=icon href=/favicon.ico sizes=48x48><link rel=icon href=/i.svg type=image/svg+xml sizes=any>");
    assert_eq!((urls, n), (vec![url("i.svg")], 1));
    // La medida mas cercana por arriba, sea cual sea el orden.
    let (urls, _) = ask("<link rel=icon href=/a.png sizes=16x16><link rel=icon href=/b.png sizes=32x32><link rel=icon href=/c.png sizes=192x192>");
    assert_eq!(urls, [url("b.png")]);
    // Un tipo que no se entiende o un `media` que no toca no cuentan.
    let (urls, _) = ask("<link rel=icon href=/a.png><link rel=icon href=/b.png type=image/x-otro><link rel=icon href=/c.png media=print>");
    assert_eq!(urls, [url("a.png")]);
    // El que no llega o no se entiende deja paso al siguiente.
    let (urls, n) = ask("<link rel=icon href=/a.png><link rel=icon href=/no.svg type=image/svg+xml>");
    assert_eq!((urls, n), (vec![url("no.svg"), url("a.png")], 1));
    // En el `body`, o sin `body` a la vista, tambien.
    assert_eq!(ask("<body><p></p><link rel=icon href=/a.png>").1, 1);
}

/// HTML, `rel=icon`: sin ningun icono declarado, una pagina HTTP(S) pide `/favicon.ico` al
/// terminar de cargar.
#[test]
fn a_page_without_a_declared_icon_asks_for_favicon_ico() {
    let implicit = "https://example.test/favicon.ico";
    let ask = |head: &str, frame: bool| {
        let mut t = Test::new();
        t.host.shows_icons = true;
        t.resource(implicit, "image/png", png(16, 16, [0, 0, 255, 255]));
        if frame {
            t.page.set_frame(FrameOptions { depth: 1, origin: "https://example.test".into(), ..FrameOptions::default() });
        }
        t.load(head);
        let urls: Vec<String> = t.urls().iter().map(|u| u.to_string()).collect();
        (urls, t.host.favicons.len())
    };
    assert_eq!(ask("<p>x", false), (vec![implicit.to_string()], 1));
    // Un `href` vacio, otra relacion o un `media` que no se aplica no declaran icono.
    for head in ["<link rel=icon href=''>", "<link rel=apple-touch-icon href=/a.png>", "<link rel=icon href=/a.png media=print>"] {
        assert_eq!(ask(head, false).0, [implicit], "{head}");
    }
    // Con uno declarado, aunque falle o su tipo no se entienda, no hay mas.
    assert_eq!(ask("<link rel=icon href=/no.png>", false).0, ["https://example.test/no.png"]);
    assert!(ask("<link rel=icon href=/b.x type=image/x-otro>", false).0.is_empty());
    // Ni en un marco.
    assert!(ask("<p>x", true).0.is_empty());
    // La CSP (`img-src`) lo rige como a cualquier imagen.
    assert!(ask("<meta http-equiv=Content-Security-Policy content=\"img-src 'none'\"><p>x", false).0.is_empty());
}

/// El implicito no retrasa `load`, sale en Resource Timing como los demas iconos, y un script que
/// declara o quita uno cambia cual toca.
#[test]
fn the_implicit_icon_comes_after_load_and_gives_way_to_a_declared_one() {
    let base = "https://example.test";
    let mut t = Test::scripted();
    t.host.shows_icons = true;
    t.host.stalled.push(format!("{base}/favicon.ico"));
    t.load_pending("<p>x");
    assert_eq!(t.js("document.readyState"), "complete");
    let mut t = Test::scripted();
    t.host.shows_icons = true;
    for name in ["favicon.ico", "late.png"] {
        t.resource(&format!("{base}/{name}"), "image/png", png(8, 8, [255, 0, 0, 255]));
    }
    t.load("<script>let atLoad; onload = () => atLoad = performance.getEntriesByType('resource').length</script>");
    t.settle();
    let entries = "performance.getEntriesByType('resource').map(e => e.name.split('/').pop() + ':' + e.initiatorType).join()";
    assert_eq!(t.js("atLoad"), "0");
    assert_eq!(t.js(entries), "favicon.ico:other");
    t.js("const l = document.createElement('link'); l.rel = 'icon'; l.href = '/late.png'; document.head.append(l)");
    t.settle();
    t.js("document.querySelector('link').remove()");
    t.settle();
    let url = |n: &str| format!("{base}/{n}");
    assert_eq!(t.urls(), [url("favicon.ico"), url("late.png"), url("favicon.ico")]);
    assert_eq!(t.host.favicons.len(), 3);
}

/// El icono a medio pedir no saca el documento de la cache de ida y vuelta: se deja al congelarlo y
/// se vuelve a pedir al volver.
#[test]
fn a_pending_icon_does_not_keep_the_document_out_of_the_back_forward_cache() {
    let url = "https://example.test/favicon.ico";
    let mut t = Test::scripted();
    t.host.shows_icons = true;
    t.host.stalled.push(url.to_string());
    t.load("<p>x");
    assert_eq!(t.urls(), [url]);
    assert!(t.page.freeze(&mut t.host));
    assert_eq!(t.host.cancelled, [t.host.requests[0].0]);
    t.page.thaw(&mut t.host);
    assert_eq!(t.urls(), [url, url]);
}

#[test]
fn a_script_changes_the_favicon() {
    let red = png(8, 8, [255, 0, 0, 255]);
    let mut t = Test::scripted();
    for name in ["a", "b", "c"] {
        t.resource(&format!("https://example.test/{name}.png"), "image/png", red.clone());
    }
    t.load("<link id=l rel=icon href=/a.png>");
    let url = |n: &str| format!("https://example.test/{n}.png");
    assert_eq!(t.urls(), [url("a")]);
    t.js("document.getElementById('l').href = '/b.png'");
    t.settle();
    assert_eq!(t.urls(), [url("a"), url("b")]);
    t.js("const n = document.createElement('link'); n.rel = 'icon'; n.href = '/c.png'; document.head.appendChild(n)");
    t.settle();
    assert_eq!(t.urls(), [url("a"), url("b"), url("c")]);
    assert_eq!(t.host.favicons.len(), 3);
    // Al quitarlo vuelve el que queda.
    t.js("document.head.lastChild.remove()");
    t.settle();
    assert_eq!(t.urls(), [url("a"), url("b"), url("c"), url("b")]);
}

#[test]
fn a_vector_favicon_is_drawn_small_with_its_colours() {
    let mut t = Test::new();
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 640 320'><rect width='640' height='320' fill='#ff8000' fill-opacity='.5'/></svg>";
    t.resource("https://example.test/i.svg", "image/svg+xml", svg);
    t.load("<link rel=icon href=/i.svg type=image/svg+xml sizes=any>");
    assert_eq!(t.host.favicons, [(32, 16)]);
    // RGBA sin premultiplicar.
    let p = &t.host.favicon_pixels[(8 * 32 + 16) * 4..][..4];
    assert!(p.iter().zip([255u8, 128, 0, 128]).all(|(a, b)| a.abs_diff(b) <= 2), "{p:?}");

    // Sin medidas ni `viewBox` se dibuja en un cuadrado; con su tipo vale aunque empiece por un
    // comentario largo.
    let comment = "licencia ".repeat(200);
    let svg = format!("<?xml version='1.0'?><!-- {comment} --><svg xmlns='http://www.w3.org/2000/svg'><circle cx='50%' cy='50%' r='16' fill='#f00'/></svg>");
    let mut t = Test::new();
    t.resource("https://example.test/i.svg", "image/svg+xml", svg);
    t.load("<link rel=icon href=/i.svg>");
    assert_eq!(t.host.favicons, [(32, 32)]);
    assert_eq!(t.host.favicon_pixels[(16 * 32 + 16) * 4..][..4], [255, 0, 0, 255]);

    // `prefers-color-scheme` dentro del archivo sigue al de la pagina.
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8'><style>rect{fill:#000}@media (prefers-color-scheme:dark){rect{fill:#fff}}</style><rect width='8' height='8'/></svg>";
    for (dark, grey) in [(false, 0), (true, 255)] {
        let mut t = Test::new();
        t.page.set_dark(&mut t.host, dark);
        t.resource("https://example.test/i.svg", "image/svg+xml", svg);
        t.load("<link rel=icon href=/i.svg>");
        assert_eq!(t.host.favicon_pixels[..4], [grey, grey, grey, 255], "oscuro={dark}");
    }

    // Un archivo que no es un SVG de verdad no pone icono.
    let mut t = Test::new();
    t.resource("https://example.test/i.svg", "image/svg+xml", "<svg");
    t.load("<link rel=icon href=/i.svg>");
    assert!(t.host.favicons.is_empty());
}

#[test]
fn plain_text_and_image_documents() {
    let mut t = Test::new();
    t.load_as("https://example.test/a.txt", "text/plain; charset=iso-8859-1", b"<b>no es html</b>\nl\xednea & fin");
    let doc = t.page.document().unwrap();
    assert!(doc.text_content(doc.root()).contains("<b>no es html</b>\nl\u{ed}nea & fin"));
    assert!(glyph_runs(&t.paint()) >= 2);

    let mut t = Test::new();
    t.load_as("https://example.test/foto.png", "image/png", &png(40, 20, [255, 0, 0, 255]));
    assert!(t.host.requests.is_empty());
    assert_eq!(t.host.titles.last().map(String::as_str), Some("foto.png (40\u{d7}20)"));
    assert_eq!(images(&t.paint()), 1);
}

#[test]
fn failed_document_reports_failure_but_shows_content() {
    let mut t = Test::new();
    t.page.load_document(&mut t.host, &head("https://example.test/", "text/html; charset=utf-8"), None);
    t.page.document_data(&mut t.host, b"<p id=p>parcial");
    t.page.document_end(&mut t.host, true);
    t.settle();
    assert_eq!(t.host.states.last(), Some(&LoadState::Failed));
    assert!(t.rect("p")[3] > 0.0);
}

#[test]
fn new_document_cancels_pending_requests() {
    let mut t = Test::new();
    t.page.load_document(&mut t.host, &head("https://example.test/", "text/html; charset=utf-8"), None);
    t.page.document_data(&mut t.host, b"<link rel=stylesheet href=lenta.css><img src=a.png>");
    assert_eq!(t.host.requests.len(), 2);
    t.page.load_document(&mut t.host, &head("https://example.test/b", "text/html; charset=utf-8"), None);
    assert_eq!(t.host.cancelled.len(), 2);
    // Las respuestas tardias del documento anterior no hacen nada.
    t.page.fetch_end(&mut t.host, 1, true);
    t.page.document_end(&mut t.host, false);
    t.settle();
    assert_eq!(t.host.states.last(), Some(&LoadState::Complete));
}

#[test]
fn messages_to_the_host_are_few() {
    let mut t = Test::new();
    let mut html = String::from("<!DOCTYPE html><title>t</title>");
    for i in 0..2000 {
        html.push_str(&format!("<p>parrafo {i}</p>"));
    }
    t.page.load_document(&mut t.host, &head("https://example.test/", "text/html; charset=utf-8"), None);
    for c in html.as_bytes().chunks(512) {
        t.page.document_data(&mut t.host, c);
    }
    t.page.document_end(&mut t.host, false);
    t.settle();
    assert!(t.host.states.len() <= 12, "{} cambios de estado", t.host.states.len());
    assert_eq!(t.host.titles.len(), 1);
}

#[test]
fn a_big_document_arriving_in_pieces_is_not_laid_out_for_each_one() {
    let mut t = Test::new();
    let h = head("https://example.test/grande", "text/html; charset=utf-8");
    t.page.load_document(&mut t.host, &h, None);
    t.page.document_data(&mut t.host, b"<!DOCTYPE html><body style='margin:0'>");
    let (pieces, mut passes) = (300, 0);
    for i in 0..pieces {
        let before = t.host.damage.len();
        let piece: String = (0..20).map(|k| format!("<p style='margin:0;height:10px'><b>fila</b> {i} <i>{k}</i></p>")).collect();
        t.page.document_data(&mut t.host, piece.as_bytes());
        passes += usize::from(t.host.damage.len() > before);
    }
    assert!(passes < pieces / 2, "{passes} pasadas para {pieces} trozos");
    // Al acabar esta todo, sin esperar a nada.
    t.page.document_data(&mut t.host, b"<p id=fin style='margin:0'>fin</p>");
    t.page.document_end(&mut t.host, false);
    assert_eq!(t.rect("fin")[1], 60000.0);
}

/// `document.currentScript` como Chrome: el elemento en todo script clasico y en sus
/// microtareas; `null` en modulos, arboles de sombra y tareas posteriores.
#[test]
fn current_script_names_the_running_classic_script() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/e.js", "text/javascript", "log('externo'); Promise.resolve().then(() => log('externo micro'))");
    t.resource("https://example.test/dir/d.js", "text/javascript", "log('dinamico'); queueMicrotask(() => log('dinamico micro'))");
    t.load(
        "<!DOCTYPE html><script>function log(t) { console.log(t + '=' + (document.currentScript && document.currentScript.id)) }</script>\
         <script id=a>log('en linea'); Promise.resolve().then(() => log('micro')); setTimeout(() => log('tarea'), 0);\
           new MutationObserver(() => log('observador')).observe(document.documentElement, {attributes: true}); document.documentElement.dataset.x = 1;\
           (async () => { await 0; log('tras await') })();</script>\
         <script id=e src=e.js></script>\
         <script id=o>const s = document.createElement('script'); s.id = 'n'; s.textContent = \"log('anidado'); Promise.resolve().then(() => log('micro del anidado'))\"; document.documentElement.append(s); log('tras anidar');\
           const h = document.createElement('div'); document.documentElement.append(h); const i = document.createElement('script'); i.textContent = \"log('en sombra')\"; h.attachShadow({mode: 'open'}).append(i);\
           const d = document.createElement('script'); d.id = 'd'; d.src = 'd.js'; document.head.append(d);</script>\
         <script type=module id=m>log('modulo')</script>",
    );
    let mut logs = t.logs();
    logs.sort_unstable();
    let mut expected = [
        "en linea=a",
        "micro=a",
        "observador=a",
        "tras await=a",
        "tarea=null",
        "externo=e",
        "externo micro=e",
        "anidado=n",
        "tras anidar=o",
        "micro del anidado=o",
        "en sombra=null",
        "dinamico=d",
        "dinamico micro=d",
        "modulo=null",
    ];
    expected.sort_unstable();
    assert_eq!(logs, expected);
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// Un documento compuesto al que aun le falta `rest`: se manda `start`.
fn arriving(start: &str, scripts: bool) -> Test {
    let mut t = if scripts { Test::scripted_composited() } else { Test::composited() };
    let script = t.script.clone();
    t.page.load_document(&mut t.host, &head("https://example.test/dir/page.html", "text/html; charset=utf-8"), script);
    t.page.document_data(&mut t.host, start.as_bytes());
    t
}

fn painted(t: &mut Test) -> bool {
    t.page.commit(&mut t.host).is_some()
}

/// Contesta lo pedido y atiende sus tareas, sin dar el documento por terminado.
fn run(t: &mut Test) {
    for _ in 0..4 {
        t.serve();
        t.tick(0);
    }
}

/// `<link rel=expect blocking=render>` retiene el primer pintado hasta que el elemento que nombra
/// ha llegado entero, o hasta el final del documento si no existe (HTML, "render-blocking
/// mechanism"). Vale sin scripts.
#[test]
fn first_paint_waits_for_the_expected_element() {
    let expect = |attrs: &str| format!("<!DOCTYPE html><head><link rel=expect {attrs}></head><body><p>uno</p>");
    let mut t = arriving(&expect("href=#m blocking=render"), false);
    assert!(!painted(&mut t), "aun no esta el elemento");
    t.page.document_data(&mut t.host, b"<div id=m>x<b>y</b>");
    assert!(!painted(&mut t), "sigue abierto");
    t.page.document_data(&mut t.host, b"</div>");
    assert!(painted(&mut t), "ya esta entero");
    // Un `<a name>`, un nombre escapado y un elemento sin contenido.
    for (href, element) in [("#n", "<a name=n></a>"), ("#a%20b", "<div id='a b'></div>"), ("page.html#i", "<input id=i>")] {
        let mut t = arriving(&expect(&format!("href='{href}' blocking=render")), false);
        assert!(!painted(&mut t), "{href}");
        t.page.document_data(&mut t.host, element.as_bytes());
        assert!(painted(&mut t), "{href}");
    }
    // El que no existe, o el documento entero: hasta el final.
    for href in ["#nadie", "#", "page.html"] {
        let mut t = arriving(&expect(&format!("href='{href}' blocking=render")), false);
        t.page.document_data(&mut t.host, b"<div id=m></div>");
        assert!(!painted(&mut t), "{href}");
        t.page.document_end(&mut t.host, false);
        assert!(painted(&mut t), "{href}");
    }
    // No retienen: sin `blocking`, de otro documento, para otro medio, sin `href`, o ya en `body`.
    for attrs in ["href=#m", "href=otra.html#m blocking=render", "href=#m blocking=render media=print", "blocking=render"] {
        assert!(painted(&mut arriving(&expect(attrs), false)), "{attrs}");
    }
    assert!(painted(&mut arriving("<!DOCTYPE html><body><p>uno</p><link rel=expect href=#m blocking=render>", false)));
}

/// Con un elemento que no llega, el plazo de las hojas; y quitar el enlace o su `blocking` suelta.
#[test]
fn the_expected_element_has_a_deadline() {
    let doc = "<!DOCTYPE html><head><link id=l rel=expect href=#m blocking=render></head><body><p>uno</p>";
    let mut t = arriving(doc, false);
    t.tick(4_900);
    assert!(!painted(&mut t));
    t.tick(200);
    assert!(painted(&mut t));
    for change in ["l.remove()", "l.removeAttribute('blocking')", "l.media = 'print'", "l.rel = 'help'", "l.href = 'otra.html'"] {
        let mut t = arriving(doc, true);
        assert!(!painted(&mut t), "{change}");
        t.js(change);
        t.tick(0);
        assert!(painted(&mut t), "{change}");
    }
}

/// Un script con `blocking=render` retiene el primer pintado hasta ejecutarse, aunque no detenga al
/// analizador.
#[test]
fn first_paint_waits_for_a_render_blocking_script() {
    for attrs in ["async blocking=render", "defer blocking=render", "type=module blocking=render", "type=module async blocking=render"] {
        let doc = format!("<!DOCTYPE html><head><script {attrs} src=s.js></script></head><body><p>uno</p>");
        let mut t = arriving(&doc, true);
        t.resource("https://example.test/dir/s.js", "text/javascript", "window.hecho = 1");
        assert!(!painted(&mut t), "{attrs}");
        t.serve();
        // El diferido (y el modulo sin `async`) no se ejecuta hasta el final del documento.
        if attrs == "defer blocking=render" || attrs == "type=module blocking=render" {
            t.tick(0);
            assert!(!painted(&mut t), "{attrs}: aun no se ha ejecutado");
            t.page.document_end(&mut t.host, false);
        }
        run(&mut t);
        assert_eq!(t.js("window.hecho"), "1", "{attrs}");
        assert!(painted(&mut t), "{attrs}");
    }
    // Sin pedirlo, o sin JavaScript, no retiene.
    let mut t = arriving("<!DOCTYPE html><head><script async src=s.js></script></head><body><p>uno</p>", true);
    assert!(painted(&mut t));
    let mut t = arriving("<!DOCTYPE html><head><script async blocking=render src=s.js></script></head><body><p>uno</p>", false);
    assert!(painted(&mut t));
    // El que anade un script antes del `body`, tambien.
    let mut t = arriving(
        "<!DOCTYPE html><head><script>const s = document.createElement('script'); s.src = 's.js'; s.blocking = 'render'; \
         document.head.append(s)</script></head><body><p>uno</p>",
        true,
    );
    assert_eq!(t.js("s.blocking + ' ' + s.blocking.supports('render') + ' ' + document.createElement('link').relList.supports('expect')"), "render true true");
    assert!(!painted(&mut t));
    t.resource("https://example.test/dir/s.js", "text/javascript", "window.hecho = 1");
    run(&mut t);
    assert!(painted(&mut t));
}

/// `pagereveal` espera a lo mismo que el primer pintado.
#[test]
fn page_reveal_waits_for_the_expected_element() {
    let mut t = arriving(
        "<!DOCTYPE html><head><link rel=expect href=#m blocking=render><script>\
         var vistos = []; addEventListener('pagereveal', () => vistos.push(!!document.getElementById('m')))</script></head><body><p>uno</p>",
        true,
    );
    for _ in 0..4 {
        t.tick(20);
        painted(&mut t);
    }
    assert_eq!(t.js("vistos.join()"), "");
    t.page.document_data(&mut t.host, b"<div id=m></div>");
    for _ in 0..4 {
        t.tick(20);
        painted(&mut t);
    }
    assert_eq!(t.js("vistos.join()"), "true");
}
