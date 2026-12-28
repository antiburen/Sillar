//! Un renderer de verdad, lanzado aislado por el navegador en Linux: carga una pagina servida desde
//! memoria con script, estilos y texto y devuelve el dibujo, que mide y pinta igual que la misma
//! pagina cargada por el motor fuera del aislamiento. Y sus caidas se recogen como caidas.
//!
//! El mismo binario de prueba hace de renderer (las pruebas `*_child_entry`, solo si las lanzo
//! `sandbox::launch`). Necesita que el sistema deje crear espacios de usuario a este ejecutable.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use sillar::host::fonts::FontShare;
use sillar::host::{GoneReason, HostConfig, NetContext, PageEvent, PageOptions, Processes, SiteKey};
use sillar::storage::LocalStorage;
use sillar_engine::Page;
use sillar_engine::host::*;
use sillar_net::{Client, Config, Request};
use sillar_sys::sandbox;
use sillar_url::Url;
use std::cell::RefCell;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WIDTH: u32 = 800;
const HEIGHT: u32 = 600;

/// Solo protege de una prueba colgada.
const PATIENCE: Duration = Duration::from_secs(120);

#[test]
fn renderer_child_entry() {
    if sandbox::is_sandboxed_child() {
        sillar::renderer::child_main(sillar::renderer::ENGINE);
    }
}

/// Como muere el hijo de la prueba de caidas.
const CRASH: &str = "SILLAR_PRUEBA_CAIDA";

#[test]
fn crashing_child_entry() {
    if sandbox::is_sandboxed_child() {
        match std::env::var(CRASH).as_deref() {
            // El primer proceso de su espacio no recibe su propio `SIGABRT`: acaba en `SIGSEGV`.
            Ok("abort") => std::process::abort(),
            // Una llamada que el filtro no admite: `SIGSYS`.
            _ => drop(TcpListener::bind("127.0.0.1:0")),
        }
    }
}

/// Cada familia en tres estilos, medida por el script (lienzo y cajas) y pintada.
fn document() -> String {
    const FAMILIES: [&str; 12] = [
        "serif",
        "sans-serif",
        "monospace",
        "system-ui",
        "cursive",
        "fantasy",
        "emoji",
        "'DejaVu Sans'",
        "'Liberation Serif'",
        "Arial",
        "'Times New Roman'",
        "'Courier New'",
    ];
    let mut body = String::new();
    for (i, family) in FAMILIES.iter().enumerate() {
        for (j, style) in ["", "font-weight:bold;", "font-style:italic;"].iter().enumerate() {
            body += &format!(
                "<p id=p{i}-{j} style=\"font-family:{family};{style}\">Ag 0123 \u{e9}\u{f1} \u{1f642} \u{65e5}\u{672c} \u{d55c} \u{639}\u{631} \u{5e9} \u{939}\u{93f} \u{e44}</p>"
            );
        }
    }
    let families = FAMILIES.map(|f| format!("\"{f}\"")).join(",");
    format!(
        "<!doctype html><meta charset=utf-8><title>aislado</title>\
         <style>body{{margin:4px;display:grid;grid-template-columns:repeat(3,260px);align-content:start;gap:2px}}\
         p{{margin:0;font-size:15px;white-space:nowrap;width:max-content;color:#123}}\
         #cuenta{{background:#fc0;padding:2px}}</style>{body}<p id=cuenta>sin script</p>\
         <script>\
         const c = document.createElement('canvas').getContext('2d');\
         for (const f of [{families}]) for (const s of ['', 'bold ', 'italic ']) {{\
           c.font = s + '15px ' + f;\
           const m = c.measureText(document.querySelector('p').textContent);\
           console.log('medida ' + s + f + ' ' + m.width + ' ' + m.actualBoundingBoxAscent + ' ' + m.actualBoundingBoxDescent);\
         }}\
         for (const p of document.querySelectorAll('p')) {{\
           const r = p.getBoundingClientRect();\
           console.log('caja ' + p.id + ' ' + r.x + ' ' + r.y + ' ' + r.width + ' ' + r.height);\
         }}\
         document.getElementById('cuenta').textContent = 'con script: ' + [1, 2, 3].reduce((a, b) => a + b);\
         console.log('listo');\
         </script>"
    )
}

/// Lo que escribio el script, sin lo que le ponga delante o detras quien lo recoge.
fn measures<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    lines.into_iter().filter_map(|l| l.find("medida ").or_else(|| l.find("caja ")).map(|at| l[at..].lines().next().unwrap_or_default().to_owned())).collect()
}

// ---------- la misma pagina en el motor, sin aislar ----------

#[derive(Default)]
struct Outside {
    requests: u32,
    console: Vec<String>,
}

impl Host for Outside {
    fn fetch(&mut self, _: FetchRequest) -> RequestId {
        self.requests += 1;
        self.requests
    }
    fn cancel_fetch(&mut self, _: RequestId) {}
    fn set_title(&mut self, _: &str) {}
    fn set_favicon(&mut self, _: u32, _: u32, _: Vec<u8>) {}
    fn set_cursor(&mut self, _: Cursor) {}
    fn wheel_zoom(&mut self, _: bool) {}
    fn set_hover_link(&mut self, _: Option<&str>) {}
    fn navigate(&mut self, _: NavigationRequest) {}
    fn context_menu(&mut self, _: ContextMenu) {}
    fn load_state(&mut self, _: LoadState, _: f32) {}
    fn find_result(&mut self, _: u32, _: u32, _: u32) {}
    fn warn(&mut self, _: &str, _: &str) {}
    fn clipboard_write(&mut self, _: u32, _: u32, _: Clipboard) {}
    fn clipboard_read(&mut self, _: u32, _: bool) {}
    fn same_document_navigation(&mut self, _: &sillar_webapi::HistoryUpdate) {}
    fn text_input_state(&mut self, _: bool, _: bool, _: u8, _: sillar_gfx::IRect, _: Option<(String, usize, usize)>) {}
    fn invalidate(&mut self, _: Option<sillar_gfx::IRect>) {}
    fn request_frame(&mut self) {}
    fn digest(&mut self, _: HashAlg, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
    fn console(&mut self, _: ConsoleLevel, message: &str, _: &str, _: u32) {
        self.console.push(message.into());
    }
}

struct Services;

impl ScriptServices for Services {
    fn random_bytes(&mut self, out: &mut [u8]) {
        out.fill(0);
    }
    fn digest(&mut self, _: DigestAlg, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

/// Las medidas y los pixeles de `html` cargado en el motor con las fuentes leidas del disco.
fn outside(url: &str, html: &str) -> (Vec<String>, Vec<u8>) {
    let fonts = Arc::new(sillar_text::FontDb::system(64 << 20));
    let options = sillar_engine::host::PageOptions {
        fonts,
        width: WIDTH,
        height: HEIGHT,
        scale: 1.0,
        zoom: 1.0,
        visible: true,
        dark: false,
        reduced_motion: false,
        composited: false,
        waker: Arc::new(|| {}),
    };
    let script = ScriptOptions {
        services: Rc::new(RefCell::new(Services)),
        referrer: String::new(),
        languages: vec!["es-ES".into(), "es".into()],
        cookies_allowed: true,
        data_blocked: false,
        heap_bytes: 64 << 20,
        task_time: PATIENCE,
        budget_clock: None,
        time_origin_ms: 0.0,
        navigation: Default::default(),
        cross_origin_isolated: false,
        budget: Default::default(),
        canvas_noise: true,
        pdf_viewer: true,
        audio_thread: None,
        time_zone: Vec::new(),
        zone: String::new(),
        inherited: None,
    };
    let head = ResponseHead { url: url.into(), status: 200, content_type: "text/html".into(), status_text: "OK".into(), ..ResponseHead::default() };
    let (mut page, mut host) = (Page::new(options), Outside::default());
    page.load_document(&mut host, &head, Some(script));
    page.document_data(&mut host, html.as_bytes());
    page.document_end(&mut host, false);
    let end = Instant::now() + PATIENCE;
    while !host.console.iter().any(|l| l == "listo") {
        assert!(Instant::now() < end, "el motor no acaba: {:?}", host.console);
        page.tick(&mut host, Instant::now());
    }
    page.tick(&mut host, Instant::now());
    let list = page.paint(&mut host).list;
    let raster = sillar_gfx::Renderer::new(sillar_gfx::RenderOptions { threads: 1, ..Default::default() }, 4 << 20, 1 << 20);
    let mut pixels = vec![0u8; (WIDTH * HEIGHT * 4) as usize];
    raster.render(&list, &mut pixels, WIDTH, HEIGHT, WIDTH as usize * 4, &[]);
    (measures(host.console.iter().map(String::as_str)), pixels)
}

// ---------- el navegador y su renderer aislado ----------

/// Sirve `html` desde memoria en el equipo.
fn serve(html: String) -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let (mut head, mut b) = (Vec::new(), [0u8; 1]);
            while !head.ends_with(b"\r\n\r\n") && matches!(s.read(&mut b), Ok(1)) {
                head.push(b[0]);
            }
            let answer = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len());
            let _ = s.write_all(answer.as_bytes());
        }
    });
    Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap()
}

fn config(entry: &str, env: Vec<(OsString, OsString)>) -> HostConfig {
    HostConfig {
        launch_args: [entry, "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect(),
        launch_env: env,
        // Un renderer que tarda con la maquina cargada no deja de contestar.
        freeze_timeout: Duration::from_secs(600),
        hang_timeout: Duration::from_secs(600),
        ..HostConfig::default()
    }
}

/// Un navegador y una pagina suya en `url`, con su renderer recien lanzado.
fn open(cfg: HostConfig, url: &Url) -> (Processes, u32, NetContext) {
    let client = Client::new(Config { incognito: true, ..Config::default() }).unwrap();
    client.allow_http("127.0.0.1");
    let net = NetContext { client, storage: Arc::new(LocalStorage::new()), incognito: true };
    let mut p = Processes::new(cfg, Arc::new(FontShare::system()), Arc::new(|| {}));
    let options = PageOptions { key: SiteKey::for_url(url, true), net: net.clone(), width: WIDTH, height: HEIGHT, scale: 1.0, zoom: 1.0, visible: true };
    let page = p.create_page(options).unwrap();
    (p, page, net)
}

/// Por que se fue el renderer de la pagina, si ya se fue.
fn gone(p: &mut Processes) -> Option<GoneReason> {
    p.wait(Duration::from_millis(50));
    let mut events = Vec::new();
    p.poll(&mut events);
    events.into_iter().find_map(|e| match e {
        PageEvent::Gone { reason, .. } => Some(reason),
        _ => None,
    })
}

#[test]
fn an_isolated_renderer_draws_a_page_like_the_engine_outside() {
    let html = document();
    let url = serve(html.clone());
    let (want_measures, want) = outside(url.as_ref(), &html);
    // 36 medidas de lienzo y 37 cajas.
    assert_eq!(want_measures.len(), 73, "{want_measures:?}");

    let (mut p, page, net) = open(config("renderer_child_entry", Vec::new()), &url);
    let (head, body, _) = net.client.fetch(Request::navigate(url)).collect().unwrap();
    let doc = p.load_document(page, &head, String::new(), 1).unwrap();
    assert!(p.document_data(page, doc, &body));
    p.document_end(page, doc, None);
    let end = Instant::now() + PATIENCE;
    let mut done = false;
    let differing = loop {
        if let Some(reason) = gone(&mut p) {
            panic!("el renderer se fue: {reason:?}\n{}", p.console(page).join("\n"));
        }
        done |= p.console(page).iter().any(|l| l.contains("listo"));
        let differing =
            p.content(page).filter(|i| (i.width, i.height) == (WIDTH, HEIGHT)).map(|i| i.data.chunks(4).zip(want.chunks(4)).filter(|(a, b)| a != b).count());
        // El fotograma con lo que cambio el script llega despues que su aviso.
        if done && differing == Some(0) || Instant::now() > end {
            break differing;
        }
    };
    let console = p.console(page);
    assert!(done, "sin terminar: {console:?}");
    let got = measures(console.iter().map(String::as_str));
    assert_eq!(got.len(), want_measures.len(), "{console:?}");
    for (inside, outside) in got.iter().zip(&want_measures) {
        assert_eq!(inside, outside, "dentro y fuera");
    }
    assert_eq!(differing, Some(0), "pixeles distintos");
    // Hay dibujo: texto y el fondo de lo que puso el script.
    let inked = want.chunks(4).filter(|p| p[..3] != [255, 255, 255]).count();
    assert!(inked > 2000, "{inked}");
    println!("{} medidas iguales y {inked} pixeles con tinta iguales", got.len());
}

#[test]
fn a_renderer_that_aborts_or_breaks_the_filter_is_a_crash() {
    for (how, signal) in [("abort", 11), ("socket", 31)] {
        let url = Url::parse("http://127.0.0.1/").unwrap();
        let (mut p, ..) = open(config("crashing_child_entry", vec![(CRASH.into(), how.into())]), &url);
        let end = Instant::now() + PATIENCE;
        let reason = loop {
            if let Some(reason) = gone(&mut p) {
                break reason;
            }
            assert!(Instant::now() < end, "sigue vivo: {how}");
        };
        assert!(matches!(reason, GoneReason::Crashed(Some(c)) if c == sandbox::SIGNALED + signal), "{how}: {reason:?}");
    }
}
