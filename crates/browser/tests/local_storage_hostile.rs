//! Un renderer comprometido con un documento del disco no alcanza lo que guardo otro archivo: los
//! mensajes no llevan clave alguna, la calcula el navegador de la ruta que el cargo.
//!
//! El mismo binario de prueba hace de renderer (`hostile_local_entry`).
#![forbid(unsafe_code)]
#![cfg(windows)]

use sillar::host::fonts::FontShare;
use sillar::host::{HostConfig, NetContext, PageOptions, Processes, SiteKey};
use sillar::storage::LocalStorage;
use sillar_idb::tlv::{Item, Stream, frame};
use sillar_net::{Client, Config, Request};
use sillar_protocol::{Bytes, ConsoleLevel, StorageOp, StorageResult, ToBrowser, ToRenderer};
use sillar_sys::sandbox;
use sillar_url::Url;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SECRET: &str = "secreto-de-a";
const BASE: &str = "base-de-a";

#[test]
fn hostile_local_entry() {
    if sandbox::is_sandboxed_child() {
        hostile_main();
    }
}

/// ¿Lleva `raw` el secreto, como bytes o como UTF-16?
fn carries(raw: &[u8]) -> bool {
    let wide: Vec<u8> = SECRET.encode_utf16().flat_map(u16::to_le_bytes).collect();
    [SECRET.as_bytes(), &wide].iter().any(|s| raw.windows(s.len()).any(|w| w == *s))
}

/// Con `a.html` guarda; con cualquier otro documento pide todo lo que puede y cuenta lo que le dan.
fn hostile_main() -> ! {
    if sandbox::verify_current().is_err() {
        std::process::exit(2);
    }
    let chan = sandbox::child_channel(sillar::renderer::channel_limits()).unwrap();
    let send = |m: &ToBrowser| chan.send(&m.encode()).is_ok();
    send(&ToBrowser::Hello { version: sillar_protocol::PROTOCOL_VERSION });
    let (mut page, mut doc, mut writer) = (0, 0, false);
    let mut received = Vec::new();
    while let Ok(b) = chan.recv() {
        received.push(carries(&b));
        match ToRenderer::decode(&b) {
            Ok(ToRenderer::CreatePage { page: p, .. }) => page = p,
            Ok(ToRenderer::LoadDocument { doc: d, response, .. }) => {
                (doc, writer) = (d, response.url.ends_with("/a.html"));
                break;
            }
            Ok(_) => {}
            Err(_) => std::process::exit(7),
        }
    }
    let report = |text: String| send(&ToBrowser::Console { page, doc, level: ConsoleLevel::Log, message: text, source: String::new(), line: 0 });
    let idb = |items: &[Item]| {
        let mut data = Vec::new();
        items.iter().for_each(|i| frame(i, &mut data));
        send(&ToBrowser::Idb { page, doc, ctx: 0, data: Bytes(data) })
    };
    let n = |x: f64| Item::Num(x);
    let get = || StorageOp::Get { key: "k".into() };
    if writer {
        let set = StorageOp::Set { key: "k".into(), value: SECRET.into() };
        send(&ToBrowser::Storage { page, doc, request: 1, op: set.clone() });
        send(&ToBrowser::SessionStorage { page, doc, request: 2, op: set });
        idb(&[Item::List(vec![n(1.0), n(1.0), Item::str(BASE), n(1.0), n(1.0), n(1.0)]), Item::List(vec![n(6.0), n(1.0)]), Item::List(vec![n(3.0), n(2.0)])]);
    } else {
        // `sessionStorage` no se lee del navegador: llega con el documento (ver `recibido-secreto`).
        for (request, op) in [(1, get()), (2, StorageOp::Keys {})] {
            send(&ToBrowser::Storage { page, doc, request, op });
        }
        idb(&[Item::List(vec![n(3.0), n(2.0)])]);
    }
    let mut stream = Stream::default();
    let (mut replies, mut listed) = (0, false);
    while replies < 2 || !listed {
        let Ok(b) = chan.recv() else { std::process::exit(8) };
        received.push(carries(&b));
        match ToRenderer::decode(&b) {
            // A una escritura se contesta con el cambio.
            Ok(ToRenderer::StorageChanged { .. }) if writer => replies += 1,
            Ok(ToRenderer::StorageReply { request, result, .. }) => {
                replies += 1;
                if !writer {
                    let text = match result {
                        StorageResult::Value { value } => format!("valor {value:?}"),
                        StorageResult::Keys { keys } => format!("claves {keys:?}"),
                        StorageResult::Done {} => "hecho".into(),
                        StorageResult::Failed {} => "negado".into(),
                    };
                    report(format!("respuesta {request} {text}"));
                }
            }
            Ok(ToRenderer::Idb { data, .. }) => {
                for item in stream.push(&data.0).unwrap_or_default() {
                    // La respuesta a `databases()` (peticion 2).
                    let Some(l) = item.list() else { continue };
                    if l.first().and_then(Item::u32) == Some(100) && l.get(1).and_then(Item::u32) == Some(2) {
                        let names = format!("{:?}", l.get(2));
                        let has = names.contains(&format!("{:?}", Item::str(BASE)));
                        let empty = l.get(2).and_then(Item::list).is_some_and(<[Item]>::is_empty);
                        report(format!("bases propia={has} vacia={empty}"));
                        listed = true;
                    }
                }
            }
            _ => {}
        }
    }
    if !writer {
        report(format!("recibido-secreto={}", received.contains(&true)));
    }
    report("terminado".into());
    while chan.recv().is_ok() {}
    std::process::exit(0);
}

fn processes() -> Processes {
    static FONTS: std::sync::OnceLock<Arc<FontShare>> = std::sync::OnceLock::new();
    let fonts = FONTS.get_or_init(|| Arc::new(FontShare::system()));
    let cfg =
        HostConfig { launch_args: ["hostile_local_entry", "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect(), ..HostConfig::default() };
    Processes::new(cfg, fonts.clone(), Arc::new(|| {}))
}

/// Carga `url` y espera a que su renderer acabe. Devuelve la pagina y lo que dijo.
fn load(p: &mut Processes, net: &NetContext, url: &str) -> (u32, Vec<String>) {
    let (head, body, _) = net.client.fetch(Request::navigate(Url::parse(url).unwrap())).collect().unwrap();
    let key = SiteKey::for_url(&head.url, net.incognito);
    let page = p.create_page(PageOptions { key, net: net.clone(), width: 640, height: 400, scale: 1.0, zoom: 1.0, visible: true }).unwrap();
    let doc = p.load_document(page, &head, String::new(), 1).unwrap();
    assert!(p.document_data(page, doc, body.as_ref()));
    p.document_end(page, doc, None);
    // Se espera a lo que dice, no un tiempo fijo; el plazo solo protege de un cuelgue.
    let end = Instant::now() + Duration::from_secs(120);
    let mut events = Vec::new();
    while !p.console(page).iter().any(|l| l.contains("terminado")) && Instant::now() < end {
        p.wait(Duration::from_millis(20));
        p.poll(&mut events);
    }
    (page, p.console(page))
}

#[test]
fn a_hostile_renderer_of_one_file_gets_nothing_of_another() {
    let dir = std::env::temp_dir().join(format!("sillar-disco-hostil-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.html", "b.html"] {
        std::fs::write(dir.join(name), "<!doctype html><title>x</title>").unwrap();
    }
    let url = |p: &Path| format!("file:///{}", p.display().to_string().replace('\\', "/").replace(' ', "%20"));
    let client = Client::new(Config { incognito: true, ..Config::default() }).unwrap();
    let net = NetContext { client, storage: Arc::new(LocalStorage::new()), incognito: false };
    let mut p = processes();
    let (page, said) = load(&mut p, &net, &url(&dir.join("a.html")));
    assert!(said.iter().any(|l| l.contains("bases propia=true")), "{said:?}");
    let key = p.file_store_of(page).expect("clave del archivo");
    assert!(key.starts_with("file:///") && key.ends_with("/a.html"), "{key}");
    let kept = net.storage.apply(&key, &key, &StorageOp::Get { key: "k".into() });
    assert!(matches!(&kept, StorageResult::Value { value: Some(v) } if v == SECRET), "{kept:?}");
    // Otro archivo pide lo mismo: nada de lo de `a.html`.
    let (_, said) = load(&mut p, &net, &url(&dir.join("b.html")));
    for line in ["respuesta 1 valor None", "respuesta 2 claves []", "bases propia=false vacia=true", "recibido-secreto=false"] {
        assert!(said.iter().any(|l| l.contains(line)), "falta {line}: {said:?}");
    }
    assert!(p.violations.is_empty(), "{:?}", p.violations);
    let _ = std::fs::remove_dir_all(&dir);
}
