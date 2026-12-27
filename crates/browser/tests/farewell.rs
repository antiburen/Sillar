//! Lo que un renderer manda en nombre de un documento ya retirado: solo sale lo que ese documento
//! tenia en su agenda, dentro de sus topes y de su plazo, y nada de ello expulsa a nadie.
//!
//! El mismo binario de prueba hace de renderer (`hostile_entry`), que manda lo que quiere.
#![forbid(unsafe_code)]

use sillar::host::fonts::FontShare;
use sillar::host::{HostConfig, NetContext, PageEvent, PageOptions, Processes, SiteKey, media};
use sillar::storage::LocalStorage;
use sillar_net::{Client, Config};
use sillar_protocol::{BroadcastOp, Bytes, ToBrowser, ToRenderer, WindowRef};
use sillar_sys::sandbox;
use sillar_url::Url;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Hace de renderer de dos pestanas: la primera que carga es la que se va y la segunda la que
/// escucha, y cuenta en su titulo lo que le llego.
#[test]
fn hostile_entry() {
    if !sandbox::is_sandboxed_child() {
        return;
    }
    if sandbox::verify_current().is_err() {
        std::process::exit(2);
    }
    let chan = sandbox::child_channel(sillar::renderer::channel_limits()).unwrap();
    let scenario = std::env::var("SILLAR_HOSTIL_AL_IRSE").unwrap_or_default();
    let send = |m: ToBrowser| {
        let _ = chan.send(&m.encode());
    };
    send(ToBrowser::Hello { version: sillar_protocol::PROTOCOL_VERSION });
    let (mut leaving, mut listener) = (None, None);
    let mut heard: BTreeMap<String, usize> = BTreeMap::new();
    while let Ok(b) = chan.recv() {
        let Ok(m) = ToRenderer::decode(&b) else { continue };
        match m {
            ToRenderer::Ping { seq } => send(ToBrowser::Pong { seq }),
            ToRenderer::LoadDocument { page, doc, .. } => match (leaving, listener) {
                (None, _) => leaving = Some((page, doc)),
                (Some((a, a1)), None) => {
                    listener = Some((page, doc));
                    let open = BroadcastOp::Open { channel: 1, name: "c".into() };
                    send(ToBrowser::Broadcast { page: a, doc: a1, ctx: 0, op: open.clone() });
                    send(ToBrowser::Broadcast { page, doc, ctx: 0, op: open });
                    send(ToBrowser::TitleChanged { page, doc, title: "listo".into() });
                }
                (Some((a, a1)), Some((other, theirs))) if page == a => {
                    if scenario == "plazo" {
                        std::thread::sleep(Duration::from_secs(3));
                    }
                    let post = |doc: u64, ctx: u32, channel: u32, data: Vec<u8>| {
                        send(ToBrowser::Broadcast { page: a, doc, ctx, op: BroadcastOp::Post { channel, data: Bytes(data) } });
                    };
                    if scenario == "bytes" {
                        for _ in 0..5 {
                            post(a1, 0, 1, [b"g:".as_slice(), &vec![b'x'; (1 << 20) - 2]].concat());
                        }
                    } else {
                        post(a1, 0, 1, b"ok1".to_vec());
                        // Un canal, un contexto y un numero de documento que no son suyos.
                        post(a1, 0, 99, b"canal".to_vec());
                        post(a1, 5, 1, b"contexto".to_vec());
                        post(theirs, 0, 1, b"documento".to_vec());
                        // En nombre de la que escucha, con el numero de la que se va.
                        send(ToBrowser::Broadcast { page: other, doc: a1, ctx: 0, op: BroadcastOp::Post { channel: 1, data: Bytes(b"pagina".to_vec()) } });
                        // Ventanas y puertos que no tenia.
                        for target in
                            [WindowRef::Parent {}, WindowRef::Top {}, WindowRef::Opener {}, WindowRef::Member { page: other }, WindowRef::Window { id: 1 }]
                        {
                            send(ToBrowser::PostMessage { page: a, doc: a1, target, target_origin: "*".into(), data: Bytes(vec![0]), ports: Vec::new() });
                        }
                        send(ToBrowser::PortMessage { page: a, doc: a1, port: 7, data: Bytes(vec![0]), ports: Vec::new() });
                        // El que abre al irse si vale.
                        send(ToBrowser::Broadcast { page: a, doc: a1, ctx: 0, op: BroadcastOp::Open { channel: 2, name: "c".into() } });
                        post(a1, 0, 2, b"ok2".to_vec());
                        for _ in 0..300 {
                            post(a1, 0, 1, b"m".to_vec());
                        }
                    }
                    // El documento nuevo habla: lo de antes ya no vale.
                    send(ToBrowser::Broadcast { page: a, doc, ctx: 0, op: BroadcastOp::Open { channel: 1, name: "c".into() } });
                    post(doc, 0, 1, b"fin".to_vec());
                    post(a1, 0, 1, b"tarde".to_vec());
                    post(doc, 0, 1, b"cierre".to_vec());
                }
                _ => {}
            },
            // Lo de `pagehide` va antes de la respuesta; despues, congelada, nada.
            ToRenderer::Freeze { page } => {
                let Some(((a, a1), (other, theirs))) = leaving.zip(listener).filter(|((a, _), _)| *a == page) else { continue };
                let post = |page: u32, doc: u64, channel: u32, data: &[u8]| {
                    send(ToBrowser::Broadcast { page, doc, ctx: 0, op: BroadcastOp::Post { channel, data: Bytes(data.to_vec()) } });
                };
                post(a, a1, 1, b"ok1");
                send(ToBrowser::Frozen { page: a, doc: a1, ok: true });
                post(a, a1, 1, b"tarde");
                send(ToBrowser::Broadcast { page: other, doc: theirs, ctx: 0, op: BroadcastOp::Open { channel: 2, name: "c".into() } });
                post(other, theirs, 2, b"cierre");
            }
            ToRenderer::Broadcast { page, doc, data, .. } => {
                send(ToBrowser::Broadcast { page, doc, ctx: 0, op: BroadcastOp::Delivered { bytes: data.0.len() as u64 } });
                let tag = String::from_utf8_lossy(data.0.split(|&c| c == b':').next().unwrap_or_default()).into_owned();
                if tag == "cierre" {
                    let title = heard.iter().map(|(tag, n)| format!("{tag}={n}")).collect::<Vec<_>>().join(" ");
                    send(ToBrowser::TitleChanged { page, doc, title });
                } else {
                    *heard.entry(tag).or_default() += 1;
                }
            }
            ToRenderer::FrameMessage { .. } => *heard.entry("ventana".into()).or_default() += 1,
            ToRenderer::PortMessage { .. } => *heard.entry("puerto".into()).or_default() += 1,
            _ => {}
        }
    }
    std::process::exit(0);
}

/// Un servidor en 127.0.0.1 con una pagina vacia.
fn serve() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let _ = s.read(&mut [0; 4096]);
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx");
        }
    });
    url
}

/// Lo que oye la segunda pestana cuando la primera cambia de documento.
fn heard(scenario: &str) -> String {
    let url = serve();
    let cfg = HostConfig {
        launch_args: ["hostile_entry", "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect(),
        launch_env: vec![(OsString::from("SILLAR_HOSTIL_AL_IRSE"), OsString::from(scenario))],
        media: media::MediaConfig { null_audio: true, ..Default::default() },
        hang_cap: if scenario == "plazo" { Duration::from_secs(2) } else { HostConfig::default().hang_cap },
        ..HostConfig::default()
    };
    let client = Client::new(Config { incognito: true, ..Config::default() }).unwrap();
    client.allow_http("127.0.0.1");
    let net = NetContext { client, storage: Arc::new(LocalStorage::new()), incognito: true };
    let mut p = Processes::new(cfg, Arc::new(FontShare::system()), Arc::new(|| {}));
    let load = |p: &mut Processes, page: u32| {
        let (head, body, _) = net.client.fetch(sillar_net::Request::navigate(Url::parse(&url).unwrap())).collect().unwrap();
        let doc = p.load_document(page, &head, String::new(), 1).unwrap();
        assert!(p.document_data(page, doc, &body));
        p.document_end(page, doc, None);
    };
    let pages: Vec<u32> = (0..2)
        .map(|_| {
            let key = SiteKey::for_url(&Url::parse(&url).unwrap(), true);
            let page = p.create_page(PageOptions { key, net: net.clone(), width: 64, height: 64, scale: 1.0, zoom: 1.0, visible: true }).unwrap();
            load(&mut p, page);
            page
        })
        .collect();
    let mut events = Vec::new();
    let mut title = |p: &mut Processes| {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            p.wait(Duration::from_millis(20));
            p.poll(&mut events);
            let found = events.drain(..).find_map(|e| match e {
                PageEvent::Title { page, title } if page == pages[1] => Some(title),
                _ => None,
            });
            if let Some(t) = found {
                return t;
            }
            assert!(Instant::now() < end, "{:?}", p.violations);
        }
    };
    assert_eq!(title(&mut p), "listo");
    if scenario == "congelada" {
        p.freeze(pages[0]);
    } else {
        load(&mut p, pages[0]);
    }
    let heard = title(&mut p);
    assert!(p.violations.is_empty(), "{:?}", p.violations);
    heard
}

/// De lo que no esta en su agenda no sale nada; de lo que si, hasta 256 mensajes; y lo que llega
/// despues del primer mensaje del documento nuevo, tampoco.
#[test]
fn a_retired_document_reaches_only_what_it_had() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    assert_eq!(heard("agenda"), "fin=1 m=254 ok1=1 ok2=1");
}

#[test]
fn a_retired_document_sends_no_more_than_four_megabytes() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    assert_eq!(heard("bytes"), "fin=1 g=4");
}

#[test]
fn a_retired_document_that_takes_too_long_sends_nothing() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    assert_eq!(heard("plazo"), "fin=1");
}

#[test]
fn a_frozen_document_sends_no_more_once_it_has_answered() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    assert_eq!(heard("congelada"), "ok1=1");
}
