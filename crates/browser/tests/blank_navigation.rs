//! Navegar a `about:blank` frente a un renderer hostil, con procesos reales en sandbox.
//!
//! El mismo binario de prueba hace de renderer (`hostile_child_entry`, solo si lo lanzo
//! `sandbox::launch`). El renderer no dice de quien hereda el documento: solo pide ir. Se
//! comprueba que el navegador pone el origen que tiene apuntado de quien lo pide, y que pedirlo
//! por una pagina, un documento o una ventana que no son suyos no navega nada.
#![forbid(unsafe_code)]

use sillar::host::fonts::FontShare;
use sillar::host::{GoneReason, HostConfig, NetContext, PageEvent, PageNavigation, PageOptions, Processes, SiteKey};
use sillar::storage::LocalStorage;
use sillar_net::{Client, Config, Request};
use sillar_protocol::{ConsoleLevel, Disposition, InputEvent, Modifiers, MouseButton, ReferrerPolicy, ToBrowser, ToRenderer, WindowOp, WindowRef};
use sillar_sys::sandbox;
use sillar_url::Url;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Proceso de GPU real en estas pruebas: el navegador lo lleva activado por defecto.
#[test]
fn gpu_child_entry() {
    if sillar_sys::sandbox::is_sandboxed_child() {
        sillar::gpu::child_entry();
    }
}

#[test]
fn hostile_child_entry() {
    if sandbox::is_sandboxed_child() {
        hostile_main();
    }
}

fn fonts() -> Arc<FontShare> {
    static F: OnceLock<Arc<FontShare>> = OnceLock::new();
    F.get_or_init(|| Arc::new(FontShare::system())).clone()
}

fn server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let second = TcpListener::bind(("127.0.0.2", port)).unwrap();
    for l in [l, second] {
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                std::thread::spawn(move || {
                    let mut buf = Vec::new();
                    let mut b = [0u8; 4096];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut b) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&b[..n]),
                        }
                    }
                    let body = b"<!doctype html><title>pagina</title>";
                    // La de `/caja` va aislada por su politica de contenido.
                    let csp = if buf.starts_with(b"GET /caja ") { "Content-Security-Policy: sandbox allow-scripts\r\n" } else { "" };
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{csp}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = s.write_all(head.as_bytes());
                    let _ = s.write_all(body);
                });
            }
        });
    }
    port
}

struct Run {
    p: Processes,
    /// La pagina del que ataca, en 127.0.0.1.
    page: u32,
    /// La de otro sitio, en otro renderer.
    victim: u32,
    own: sillar_url::Origin,
    net: NetContext,
}

fn open(p: &mut Processes, net: &NetContext, url: &Url, tab: u64) -> u32 {
    let (head, body, _) = net.client.fetch(Request::navigate(url.clone())).collect().unwrap();
    let mut key = SiteKey::for_url(&head.url, true);
    // La de `/caja` va en un proceso de documentos sin origen.
    key.sandboxed = head.headers.get("content-security-policy").is_some();
    let page = create(p, net, key);
    p.tab_page(tab, page);
    let doc = p.load_document(page, &head, String::new(), 1).unwrap();
    assert!(p.document_data(page, doc, &body));
    p.document_end(page, doc, None);
    page
}

fn create(p: &mut Processes, net: &NetContext, key: SiteKey) -> u32 {
    p.create_page(PageOptions { key, net: net.clone(), width: 640, height: 400, scale: 1.0, zoom: 1.0, visible: true }).unwrap()
}

fn start(scenario: &str) -> Run {
    start_at(scenario, "/a")
}

fn start_at(scenario: &str, path: &str) -> Run {
    let port = server();
    let client = Client::new(Config { incognito: true, ..Config::default() }).unwrap();
    client.allow_http("127.0.0.1");
    client.allow_http("127.0.0.2");
    let net = NetContext { client, storage: Arc::new(LocalStorage::new()), incognito: true };
    let cfg = HostConfig {
        launch_args: ["hostile_child_entry", "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect(),
        launch_env: vec![(OsString::from("SILLAR_HOSTIL_EN_BLANCO"), OsString::from(scenario))],
        ping_interval: Duration::from_millis(300),
        hang_timeout: Duration::from_secs(20),
        popups_without_gesture: true,
        document_pip: true,
        gpu: sillar::host::gpu::GpuConfig {
            enabled: true,
            launch_args: Some(["gpu_child_entry", "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect()),
            ..Default::default()
        },
        ..HostConfig::default()
    };
    let mut p = Processes::new(cfg, fonts(), Arc::new(|| {}));
    let url = Url::parse(&format!("http://127.0.0.1:{port}{path}")).unwrap();
    let page = open(&mut p, &net, &url, 1);
    let other = Url::parse(&format!("http://127.0.0.2:{port}/b")).unwrap();
    let victim = open(&mut p, &net, &other, 2);
    assert_eq!(victim, page + 1, "el renderer hostil cuenta con ello");
    assert_ne!(p.page_pid(page), p.page_pid(victim));
    Run { p, page, victim, own: url.origin(), net }
}

/// Hace que el renderer de la pagina que ataca haga lo suyo y recoge lo que salga hasta que lo
/// diga en la consola o muera.
fn attack(r: &mut Run) -> Vec<PageEvent> {
    attack_with(r, Modifiers::default())
}

/// [`attack`] tras un clic con esas teclas.
fn attack_with(r: &mut Run, mods: Modifiers) -> Vec<PageEvent> {
    let page = r.page;
    r.p.input(page, InputEvent::MouseDown { button: MouseButton::Left, x: 10, y: 10, clicks: 1, mods });
    r.p.input(page, InputEvent::MouseUp { button: MouseButton::Left, x: 10, y: 10, mods });
    let end = Instant::now() + Duration::from_secs(60);
    let mut all = Vec::new();
    while Instant::now() < end {
        r.p.wait(Duration::from_millis(50));
        r.p.poll(&mut all);
        if r.p.console(page).iter().any(|l| l.contains("hecho")) || all.iter().any(|e| matches!(e, PageEvent::Gone { .. })) {
            break;
        }
    }
    all
}

fn navigations(events: &[PageEvent]) -> Vec<&PageNavigation> {
    events
        .iter()
        .filter_map(|e| match e {
            PageEvent::Navigate { nav, .. } => Some(&**nav),
            PageEvent::Window { nav: Some(nav), .. } => Some(&**nav),
            _ => None,
        })
        .collect()
}

/// Un documento aislado sin `allow-popups` solo abre aparte con la pulsacion con Ctrl o Mayus que
/// le entrego el navegador: una pestana por pulsacion, de una direccion de la web, y nada por
/// mucho que lo pida su renderer.
#[test]
fn a_hostile_sandboxed_renderer_opens_apart_only_what_a_ctrl_click_allows() {
    for (mods, opens) in
        [(Modifiers::default(), 0), (Modifiers { ctrl: true, ..Modifiers::default() }, 1), (Modifiers { shift: true, ..Modifiers::default() }, 1)]
    {
        let mut r = start_at("aparte", "/caja");
        let events = attack_with(&mut r, mods);
        let opened: Vec<(&str, u32)> = navigations(&events).iter().map(|n| (n.url.as_str(), n.sandbox)).collect();
        assert_eq!(opened.len(), opens, "{mods:?} {opened:?}");
        // Sin el aislamiento de quien lo pide, como en Chrome.
        assert!(opened.iter().all(|&o| o == ("http://a.invalid/uno", 0)), "{opened:?}");
    }
}

#[test]
fn what_a_blank_page_inherits_comes_from_the_browser_records() {
    let mut r = start("propio");
    let events = attack(&mut r);
    let asked: Vec<(String, String, bool)> = navigations(&events)
        .iter()
        .map(|n| (n.url.as_str().to_string(), n.inherited.as_ref().map_or("-".into(), |i| i.origin().serialize()), n.initiator == r.own))
        .collect();
    let own = r.own.serialize();
    // Ni el envio por POST ni `about:srcdoc` navegan: solo las dos peticiones buenas, con el
    // origen que el navegador tiene de quien las hace.
    assert_eq!(asked, vec![("about:blank".to_string(), own.clone(), true), ("about:blank#otra".to_string(), own, true)]);
    assert!(r.p.violations.is_empty(), "{:?}", r.p.violations);
}

/// Lo que hereda cada navegacion a `about:blank` que salio.
fn inherited(events: &[PageEvent]) -> Vec<Arc<sillar_host::Inherited>> {
    navigations(events).iter().filter_map(|n| n.inherited.clone()).collect()
}

/// La cabecera del documento vacio.
fn blank_head() -> sillar_net::ResponseHead {
    let client = Client::new(Config { incognito: true, ..Config::default() }).unwrap();
    client.fetch(Request::navigate(Url::parse("about:blank").unwrap())).collect().unwrap().0
}

/// La URL base la dice el renderer: mentirosa, cambia contra que se resuelven las direcciones y
/// nada mas (ni el origen, ni el contexto seguro, ni el proceso en el que acaba).
#[test]
fn a_lying_base_url_changes_nothing_but_how_addresses_resolve() {
    let mut r = start("base_mentirosa");
    let events = attack(&mut r);
    let asked = inherited(&events);
    assert_eq!(asked.len(), 2, "{:?}", r.p.violations);
    let (lied, plain) = (&asked[0], &asked[1]);
    assert_eq!(lied.base().as_str(), "http://inseguro.invalid/mentira/");
    // Una `data:` no es URL base: queda la direccion del documento.
    assert!(plain.base().as_str().starts_with(&r.own.serialize()), "{}", plain.base().as_str());
    for i in [lied, plain] {
        assert_eq!(*i.origin(), r.own);
        assert!(i.secure());
    }
    assert_eq!(r.p.inherited_document_key(1, lied, true), r.p.inherited_document_key(1, plain, true));
    assert!(r.p.violations.is_empty(), "{:?}", r.p.violations);
}

/// Lo heredado solo se carga en una pagina de su sitio, lo pida quien lo pida, y un `sandbox`
/// puesto despues de pedirlo deja sin origen al documento.
#[test]
fn what_is_inherited_stays_in_its_site_and_obeys_the_sandbox_of_the_moment() {
    let mut r = start("propio");
    let events = attack(&mut r);
    let mine = inherited(&events).remove(0);
    let head = blank_head();
    r.p.set_inherited(r.victim, Some(mine.clone()));
    assert_eq!(r.p.load_document(r.victim, &head, String::new(), 1), None);
    r.p.set_inherited(r.page, Some(mine.clone()));
    assert!(!r.p.opaque_document(r.page, &head));
    r.p.sandbox_tab(1, sillar_protocol::sandbox::ON);
    assert!(r.p.opaque_document(r.page, &head));
    // Ya no entra en el proceso de los documentos con origen: va a otro, y sin el suyo.
    r.p.set_inherited(r.page, Some(mine.clone()));
    assert_eq!(r.p.load_document(r.page, &head, String::new(), 2), None);
    let key = r.p.inherited_document_key(1, &mine, true);
    assert!(key.sandboxed);
    let apart = create(&mut r.p, &r.net, key);
    r.p.tab_page(1, apart);
    r.p.set_inherited(apart, Some(mine));
    assert!(r.p.opaque_document(apart, &head));
    assert!(r.p.load_document(apart, &head, String::new(), 2).is_some());
}

/// El `sandbox` de la `Content-Security-Policy` de quien lo pide tambien cuenta.
#[test]
fn the_sandbox_of_an_inherited_policy_counts() {
    let mut r = start_at("propio", "/caja");
    let events = attack(&mut r);
    let mine = inherited(&events).remove(0);
    assert!(mine.origin().is_opaque());
    r.p.set_inherited(r.page, Some(mine));
    assert!(r.p.opaque_document(r.page, &blank_head()));
}

#[test]
fn a_renderer_cannot_navigate_for_another_page_or_document() {
    for scenario in ["pagina_ajena", "doc_ajeno", "miembro_ajeno", "base_ajena", "base_enorme"] {
        let mut r = start(scenario);
        let events = attack(&mut r);
        let gone = events.iter().find_map(|e| match e {
            PageEvent::Gone { page, reason } if *page == r.page => Some(reason.clone()),
            _ => None,
        });
        assert!(matches!(gone, Some(GoneReason::Killed(_))), "{scenario}: {gone:?}");
        assert!(navigations(&events).is_empty(), "{scenario}");
        assert!(r.p.page_pid(r.victim).is_some(), "{scenario}: la otra pagina sigue");
    }
}

#[test]
fn a_renderer_cannot_navigate_a_window_it_was_never_given() {
    let mut r = start("ventana_ajena");
    let events = attack(&mut r);
    assert!(r.p.console(r.page).iter().any(|l| l.contains("hecho")), "{:?}", r.p.violations);
    assert!(navigations(&events).is_empty());
}

#[test]
fn only_an_address_takes_a_window_that_is_already_there_to_a_blank_page() {
    let mut r = start("por_nombre");
    let events = attack(&mut r);
    let windows: Vec<Option<String>> = events
        .iter()
        .filter_map(|e| match e {
            PageEvent::Window { nav, .. } => Some(nav.as_ref().and_then(|n| n.inherited.as_ref()).map(|i| i.origin().serialize())),
            _ => None,
        })
        .collect();
    // La nueva ya muestra su pagina en blanco; sin direccion no va a ninguna parte.
    assert_eq!(windows, vec![None, None, Some(r.own.serialize())]);
}

/// Pedir pagina para el documento de una emergente solo vale para una en blanco que este documento
/// abrio y que sigue abierta, y una sola vez; el navegador pone lo que hereda, no el renderer.
#[test]
fn a_renderer_gets_a_page_only_once_and_only_for_its_own_open_blank_popup() {
    let mut r = start("despierta");
    let events = attack(&mut r);
    assert!(r.p.console(r.page).iter().any(|l| l.contains("hecho")), "{:?}", r.p.violations);
    // La que se abrio con direccion va a ella como siempre, sin heredar nada.
    let blank = navigations(&events).into_iter().filter(|n| n.url.scheme() == "about");
    let loads: Vec<(String, String)> = blank.map(|n| (n.url.as_str().to_string(), n.inherited.as_ref().expect("heredado").origin().serialize())).collect();
    assert_eq!(loads, [("about:blank#una".to_string(), r.own.serialize())]);
    assert!(!events.iter().any(|e| matches!(e, PageEvent::Gone { .. })));
}

/// La ventana flotante de documento pide una pulsacion de verdad por cada una, tambien donde las
/// demas emergentes no la piden.
#[test]
fn a_renderer_gets_one_document_window_per_click() {
    let mut r = start("flotante");
    let events = attack(&mut r);
    assert!(r.p.console(r.page).iter().any(|l| l.contains("hecho")), "{:?}", r.p.violations);
    let asked = events.iter().filter(|e| matches!(e, PageEvent::Window { features: Some(f), .. } if f.picture.is_some()));
    assert_eq!(asked.count(), 1);
}

fn hostile_main() -> ! {
    if sandbox::verify_current().is_err() {
        std::process::exit(2);
    }
    let chan = sandbox::child_channel(sillar::renderer::channel_limits()).unwrap();
    let scenario = std::env::var("SILLAR_HOSTIL_EN_BLANCO").unwrap_or_default();
    let send = |m: &ToBrowser| chan.send(&m.encode()).is_ok();
    send(&ToBrowser::Hello { version: sillar_protocol::PROTOCOL_VERSION });
    let (mut page, mut doc) = (0, 0);
    while let Ok(b) = chan.recv() {
        match ToRenderer::decode(&b) {
            Ok(ToRenderer::LoadDocument { page: p, doc: d, .. }) => (page, doc) = (p, d),
            Ok(ToRenderer::Ping { seq }) => {
                send(&ToBrowser::Pong { seq });
            }
            // Solo ataca el que recibe la pulsacion.
            Ok(ToRenderer::Input { .. }) => break,
            Ok(_) => {}
            Err(_) => std::process::exit(7),
        }
    }
    let navigate = |page: u32, doc: u64, url: &str, method: &str, disposition: Disposition| ToBrowser::Navigate {
        page,
        doc,
        url: url.into(),
        method: method.into(),
        body: None,
        content_type: None,
        disposition,
        user_gesture: true,
        replace: false,
        referrer_policy: ReferrerPolicy::Default,
        form: false,
        upload: None,
        files: Vec::new(),
    };
    let to_window = |window: WindowRef| ToBrowser::NavigateFrame {
        page,
        doc,
        window: Some(window),
        name: String::new(),
        url: "about:blank".into(),
        method: "GET".into(),
        body: None,
        content_type: None,
        user_gesture: true,
        replace: false,
        form: false,
        opener: false,
        referrer_policy: ReferrerPolicy::Default,
        upload: None,
        files: Vec::new(),
    };
    let open = |key: u32, url: &str| {
        let op = WindowOp::Open {
            key,
            url: url.into(),
            name: "n".into(),
            features: None,
            noopener: false,
            referrer_policy: ReferrerPolicy::Default,
            user_gesture: true,
        };
        ToBrowser::Window { page, doc, op }
    };
    match scenario.as_str() {
        "propio" => {
            send(&navigate(page, doc, "about:blank", "POST", Disposition::CurrentTab));
            send(&navigate(page, doc, "about:srcdoc", "GET", Disposition::CurrentTab));
            send(&navigate(page, doc, "about:blank", "GET", Disposition::CurrentTab));
            send(&navigate(page, doc, "about:blank#otra", "GET", Disposition::NewForegroundTab));
        }
        "aparte" => {
            // Ni un envio, ni el documento vacio, ni otro esquema.
            send(&navigate(page, doc, "about:blank", "GET", Disposition::NewForegroundTab));
            send(&navigate(page, doc, "data:text/html,x", "GET", Disposition::NewBackgroundTab));
            let first = navigate(page, doc, "http://a.invalid/uno", "GET", Disposition::NewBackgroundTab);
            send(&first);
            send(&navigate(page, doc, "http://a.invalid/dos", "GET", Disposition::NewWindow));
            send(&first);
        }
        "base_mentirosa" => {
            let base = |url: &str| ToBrowser::DocumentBase { page, doc, url: url.into() };
            send(&base("http://inseguro.invalid/mentira/"));
            send(&navigate(page, doc, "about:blank", "GET", Disposition::CurrentTab));
            send(&base("data:text/html,x"));
            send(&navigate(page, doc, "about:blank#otra", "GET", Disposition::NewForegroundTab));
        }
        "base_ajena" => {
            send(&ToBrowser::DocumentBase { page: page + 1, doc: doc + 1, url: "http://a.invalid/".into() });
        }
        "base_enorme" => {
            send(&ToBrowser::DocumentBase { page, doc, url: format!("http://a.invalid/{}", "a".repeat(sillar_protocol::limits::MAX_URL)) });
        }
        "pagina_ajena" => {
            send(&navigate(page + 1, doc + 1, "about:blank", "GET", Disposition::CurrentTab));
        }
        "doc_ajeno" => {
            send(&navigate(page, doc + 5, "about:blank", "GET", Disposition::CurrentTab));
        }
        "miembro_ajeno" => {
            send(&to_window(WindowRef::Member { page: page + 1 }));
        }
        "despierta" => {
            let ask = |op: WindowOp| ToBrowser::Window { page, doc, op };
            let fresh = |key: u32, url: &str, noopener: bool| {
                let op = WindowOp::Open {
                    key,
                    url: url.into(),
                    name: String::new(),
                    features: None,
                    noopener,
                    referrer_policy: ReferrerPolicy::Default,
                    user_gesture: true,
                };
                ask(op)
            };
            let wake = |key: u32| ask(WindowOp::Materialize { key });
            // Una que nunca abrio.
            send(&wake(9));
            send(&fresh(1, "about:blank#una", false));
            send(&wake(1));
            send(&wake(1));
            // Sin `opener`, con direccion y ya cerrada.
            send(&fresh(2, "about:blank", true));
            send(&wake(2));
            send(&fresh(3, "http://127.0.0.1:1/", false));
            send(&wake(3));
            send(&fresh(4, "about:blank", false));
            send(&ask(WindowOp::Close { target: Some(WindowRef::Popup { key: 4 }) }));
            send(&wake(4));
        }
        "flotante" => {
            // Con una sola pulsacion, tres ventanas de documento.
            for key in 1..=3 {
                let features = sillar_protocol::PopupFeatures { width: None, height: None, left: None, top: None, picture: Some(false) };
                let op = WindowOp::Open {
                    key,
                    url: String::new(),
                    name: String::new(),
                    features: Some(features),
                    noopener: false,
                    referrer_policy: ReferrerPolicy::Default,
                    user_gesture: true,
                };
                send(&ToBrowser::Window { page, doc, op });
            }
        }
        "ventana_ajena" => {
            send(&to_window(WindowRef::Popup { key: 9 }));
            send(&to_window(WindowRef::Window { id: 2 }));
            send(&to_window(WindowRef::Window { id: 1 }));
            send(&to_window(WindowRef::Opener {}));
        }
        _ => {
            send(&open(1, "about:blank"));
            send(&open(2, ""));
            send(&open(3, "about:blank"));
        }
    }
    send(&ToBrowser::Console { page, doc, level: ConsoleLevel::Log, message: "hecho".into(), source: String::new(), line: 0 });
    while let Ok(b) = chan.recv() {
        match ToRenderer::decode(&b) {
            Ok(ToRenderer::Ping { seq }) => {
                send(&ToBrowser::Pong { seq });
            }
            Ok(_) => {}
            Err(_) => std::process::exit(7),
        }
    }
    std::process::exit(0)
}
