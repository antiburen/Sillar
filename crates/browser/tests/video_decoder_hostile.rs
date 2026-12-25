//! `VideoDecoder` frente a un renderer hostil, con el navegador y el proceso de medios reales en
//! sus sandbox.
//!
//! El mismo binario de prueba hace de renderer (`hostile_child_entry`, solo si lo lanzo
//! `sandbox::launch`) y habla el protocolo a mano. Se comprueba que lo que dice de un
//! decodificador que no tiene no hace nada, que devolver un hueco que no se le dio, pasarse de la
//! ventana de trozos o de vaciados y partir mal un trozo acaban con el, que no alcanza las paginas
//! de otro, y que al cerrar o congelar la pagina se suelta todo. Servidor solo en 127.0.0.1.
#![forbid(unsafe_code)]

use rsm_mediaproc::h264_by_hand as by_hand;
use rsm_net::{Client, Config, Request};
use rsm_protocol::codecs::{CodecEvent, CodecOp, MAX_CODEC_PART};
use rsm_protocol::{Bytes, ConsoleLevel, ToBrowser, ToRenderer};
use rsm_sys::ipc::{SharedAccess, SharedHandle, SharedMemory};
use rsm_sys::sandbox;
use rsm_url::Url;
use rsmium::host::fonts::FontShare;
use rsmium::host::media::MediaConfig;
use rsmium::host::{GoneReason, HostConfig, NetContext, PageEvent, PageOptions, Processes, SiteKey};
use rsmium::storage::LocalStorage;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn media_child_entry() {
    if sandbox::is_sandboxed_child() {
        rsmium::media::child_entry();
    }
}

#[test]
fn gpu_child_entry() {
    if sandbox::is_sandboxed_child() {
        rsmium::gpu::child_entry();
    }
}

#[test]
fn hostile_child_entry() {
    if sandbox::is_sandboxed_child() {
        hostile_main();
    }
}

const SCENARIO: &str = "RSM_HOSTIL_VIDEO";

fn server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                let mut b = [0u8; 4096];
                let _ = s.read(&mut b);
                let body = b"<!doctype html><title>x</title>";
                let out = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(out.as_bytes()).and_then(|_| s.write_all(body));
            });
        }
    });
    port
}

fn start(scenario: &str) -> Processes {
    let mut cfg = HostConfig {
        launch_args: ["hostile_child_entry", "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect(),
        launch_env: vec![(OsString::from(SCENARIO), OsString::from(scenario))],
        media: MediaConfig {
            null_audio: true,
            launch_args: Some(["media_child_entry", "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect()),
            ..MediaConfig::default()
        },
        // Un renderer que tarda con la maquina cargada no deja de contestar.
        freeze_timeout: Duration::from_secs(120),
        hang_timeout: Duration::from_secs(120),
        ..HostConfig::default()
    };
    cfg.gpu.launch_args = Some(["gpu_child_entry", "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect());
    Processes::new(cfg, Arc::new(FontShare::system()), Arc::new(|| {}))
}

/// Una pagina (su propio renderer) de ese perfil.
fn open(p: &mut Processes, incognito: bool) -> u32 {
    open_as(p, incognito, None)
}

/// Lo mismo; con `site`, en el renderer de ese otro sitio (dos paginas del mismo comparten uno).
fn open_as(p: &mut Processes, incognito: bool, site: Option<&str>) -> u32 {
    let port = server();
    let client = Client::new(Config { incognito, ..Config::default() }).unwrap();
    client.allow_http("127.0.0.1");
    let net = NetContext { client, storage: Arc::new(LocalStorage::new()), incognito };
    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    let (head, body, _) = net.client.fetch(Request::navigate(url)).collect().unwrap();
    let site = site.map_or_else(|| head.url.clone(), |s| Url::parse(s).unwrap());
    let options = PageOptions { key: SiteKey::for_url(&site, incognito), net: net.clone(), width: 640, height: 400, scale: 1.0, zoom: 1.0, visible: true };
    let page = p.create_page(options).unwrap();
    let doc = p.load_document(page, &head, String::new(), 1).unwrap();
    assert!(p.document_data(page, doc, &body));
    p.document_end(page, doc, None);
    page
}

/// Atiende al navegador hasta que `done`; el plazo solo protege de una prueba colgada.
fn pump(p: &mut Processes, what: &str, mut done: impl FnMut(&Processes, &[PageEvent]) -> bool) -> Vec<PageEvent> {
    let end = Instant::now() + Duration::from_secs(120);
    let mut all = Vec::new();
    while !done(p, &all) {
        assert!(Instant::now() < end, "{what}: sin respuesta: {all:?}");
        p.wait(Duration::from_millis(20));
        p.poll(&mut all);
    }
    all
}

fn said(p: &Processes, page: u32, what: &str) -> bool {
    p.console(page).iter().any(|l| l.contains(what))
}

fn killed(evs: &[PageEvent], page: u32) -> Option<String> {
    evs.iter().find_map(|e| match e {
        PageEvent::Gone { page: x, reason: GoneReason::Killed(why) } if *x == page => Some(why.clone()),
        _ => None,
    })
}

#[test]
fn what_a_renderer_says_of_decoders_it_does_not_have_does_nothing() {
    let mut p = start("ajeno");
    let page = open(&mut p, false);
    let evs = pump(&mut p, "ajeno", |p, _| said(p, page, "fin"));
    assert_eq!(killed(&evs, page), None);
    let console = p.console(page).join("\n");
    assert!(console.contains("fotogramas 4"), "{console}");
    // Cerrado: nada queda.
    pump(&mut p, "cerrado", |p, _| p.media.codec_use() == (0, 0));
}

#[test]
fn breaking_the_rules_of_a_decoder_kills_the_renderer() {
    let mut wrong = Vec::new();
    for (scenario, why) in [
        ("hueco_no_dado", "hueco de video no dado"),
        ("hueco_dos_veces", "hueco de video no dado"),
        ("memoria_no_dada", "hueco de una memoria de video no dada"),
        ("ventana", "trozos de video por encima de la ventana"),
        ("partes", "partes de un trozo de video desordenadas"),
        ("vaciados", "demasiados vaciados de video sin contestar"),
        ("pagina_ajena", "ajena"),
    ] {
        let mut p = start(scenario);
        let page = open(&mut p, false);
        // Tras lo prohibido dice que sigue vivo: si eso llega, no se le castigo.
        let evs = pump(&mut p, scenario, |p, e| said(p, page, "sigo vivo") || e.iter().any(|e| matches!(e, PageEvent::Gone { .. })));
        let reason = killed(&evs, page).unwrap_or_default();
        if !reason.contains(why) {
            wrong.push(format!("{scenario}: {reason:?}"));
        } else {
            // Y lo suyo se suelta.
            assert_eq!(p.media.codec_use(), (0, 0), "{scenario}");
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Los huecos de una pestana tienen tope: con imagenes de 4096x2304 (28 MiB en 2 huecos) caben
/// nueve decodificadores y el decimo falla, sin que los demas lo noten.
#[test]
fn a_tab_has_a_cap_of_frame_memory() {
    let mut p = start("tope");
    let page = open(&mut p, false);
    pump(&mut p, "tope", |p, _| said(p, page, "tope:"));
    let console = p.console(page).join("\n");
    assert!(console.contains("tope: 9 con fotograma, el 10 con fallo 3"), "{console}");
    assert_eq!(p.media.codec_use(), (9, 9 * 2 * 4096 * 2304 * 3 / 2));
    p.close_page(page);
    assert_eq!(p.media.codec_use(), (0, 0));
}

/// Y el navegador entero: con dos pestanas llenas, una tercera no consigue ni un hueco.
#[test]
fn all_tabs_together_have_a_cap_too() {
    let mut p = start("tope");
    let mut pages = Vec::new();
    for (site, want) in [
        ("http://uno.example/", "tope: 9 con fotograma, el 10 con fallo 3"),
        ("http://dos.example/", "tope: 9 con fotograma, el 10 con fallo 3"),
        ("http://tres.example/", "tope: 0 con fotograma, el 1 con fallo 3"),
    ] {
        let page = open_as(&mut p, false, Some(site));
        pump(&mut p, "tope", |p, _| said(p, page, "tope:"));
        let console = p.console(page).join("\n");
        assert!(console.contains(want), "{}: {console}", pages.len());
        pages.push(page);
    }
    assert_eq!(p.media.codec_use(), (18, 18 * 2 * 4096 * 2304 * 3 / 2));
    p.close_page(pages[0]);
    assert_eq!(p.media.codec_use().0, 9);
}

#[test]
fn private_windows_decode_apart_and_closing_or_freezing_a_page_releases_it_all() {
    let mut p = start("abierto");
    let (normal, private) = (open(&mut p, false), open(&mut p, true));
    pump(&mut p, "abierto", |p, _| said(p, normal, "decodificando") && said(p, private, "decodificando"));
    let (decoders, memory) = p.media.codec_use();
    assert_eq!(decoders, 2);
    assert!(memory > 0);
    assert_eq!(p.media.processes().len(), 2, "cada perfil, su proceso de medios");
    p.close_page(private);
    assert_eq!(p.media.codec_use().0, 1);
    p.freeze(normal);
    assert_eq!(p.media.codec_use(), (0, 0));
}

/// Un flujo de 12 imagenes de 64x64 que no reordena: cada una sale en cuanto entra.
fn stream() -> Vec<(bool, Vec<u8>)> {
    let (sps, pps) = (by_hand::sps_of(4, 4, 2), by_hand::pps());
    (0..12)
        .map(|i| {
            let slice = by_hand::slice(i == 0, i, None, 16, by_hand::tone(i));
            if i == 0 { (true, by_hand::annexb(&[&sps, &pps, &slice])) } else { (false, by_hand::annexb(&[&slice])) }
        })
        .collect()
}

fn hostile_main() -> ! {
    if sandbox::verify_current().is_err() {
        std::process::exit(2);
    }
    let chan = sandbox::child_channel(rsmium::renderer::channel_limits()).unwrap();
    let scenario = std::env::var(SCENARIO).unwrap_or_default();
    let send = |m: &ToBrowser| chan.send(&m.encode()).is_ok();
    let recv = || match chan.recv() {
        Ok(b) => match ToRenderer::decode(&b) {
            Ok(m) => m,
            Err(_) => std::process::exit(7),
        },
        Err(_) => std::process::exit(0),
    };
    send(&ToBrowser::Hello { version: rsm_protocol::PROTOCOL_VERSION });
    let mut page = 0;
    let doc = loop {
        match recv() {
            ToRenderer::CreatePage { page: p, .. } => page = p,
            ToRenderer::LoadDocument { doc, .. } => break doc,
            _ => {}
        }
    };
    let say = |text: String| {
        send(&ToBrowser::Console { page, doc, level: ConsoleLevel::Log, message: text, source: String::new(), line: 0 });
    };
    // El siguiente aviso de un decodificador; la memoria que llegue se abre (y se comprueba).
    let next = || loop {
        match recv() {
            ToRenderer::Ping { seq } => {
                send(&ToBrowser::Pong { seq });
            }
            ToRenderer::Codec { decoder, event, .. } => {
                if let CodecEvent::Memory { handle, len, .. } = event {
                    assert!(SharedMemory::open_received(SharedHandle(handle), len as usize, SharedAccess::ReadOnly).is_ok());
                }
                break (decoder, event);
            }
            _ => {}
        }
    };
    let codec = |decoder: u32, op: CodecOp| {
        send(&ToBrowser::Codec { page, doc, decoder, op });
    };
    let open = |decoder: u32| codec(decoder, CodecOp::Open { width: 0, height: 0, config: Bytes(Vec::new()) });
    let chunks = stream();
    let chunk = |decoder: u32, i: usize| {
        let (key, data) = chunks[i].clone();
        let total = data.len() as u32;
        codec(decoder, CodecOp::Chunk { number: i as u32 + 1, offset: 0, total, key, data: Bytes(data) });
    };
    // El primer fotograma del decodificador 1: su memoria y su hueco.
    let first_frame = || {
        open(1);
        chunk(1, 0);
        codec(1, CodecOp::Flush {});
        loop {
            if let (_, CodecEvent::Frame { memory, slot, .. }) = next() {
                break (memory, slot);
            }
        }
    };
    // Manda los 12 trozos respetando la ventana, sin devolver huecos, hasta tener `frames`.
    let fill = |frames: usize| {
        open(1);
        let (mut sent, mut taken, mut got) = (0, 0, 0);
        while got < frames {
            while sent < chunks.len() && sent - taken < 8 {
                chunk(1, sent);
                sent += 1;
            }
            match next().1 {
                CodecEvent::Taken { .. } => taken += 1,
                CodecEvent::Frame { .. } => got += 1,
                _ => {}
            }
        }
    };
    match scenario.as_str() {
        "ajeno" => {
            // De un decodificador que no existe.
            chunk(9, 0);
            codec(9, CodecOp::Free { memory: 5, slot: 0 });
            codec(9, CodecOp::Flush {});
            codec(9, CodecOp::Reset { generation: 1 });
            codec(9, CodecOp::Close {});
            open(1);
            for i in 0..4 {
                chunk(1, i);
            }
            codec(1, CodecOp::Flush {});
            let mut frames = 0;
            loop {
                match next().1 {
                    CodecEvent::Frame { memory, slot, .. } => {
                        frames += 1;
                        codec(1, CodecOp::Free { memory, slot });
                    }
                    CodecEvent::Flushed { .. } => break,
                    CodecEvent::Error { .. } => std::process::exit(5),
                    _ => {}
                }
            }
            say(format!("fotogramas {frames}"));
            codec(1, CodecOp::Close {});
            // Lo de uno ya cerrado tampoco.
            codec(1, CodecOp::Free { memory: 1, slot: 0 });
            say("fin".into());
        }
        "hueco_no_dado" => {
            let (memory, slot) = first_frame();
            codec(1, CodecOp::Free { memory, slot: (slot + 1) % 2 });
        }
        "hueco_dos_veces" => {
            let (memory, slot) = first_frame();
            codec(1, CodecOp::Free { memory, slot });
            codec(1, CodecOp::Free { memory, slot });
        }
        "memoria_no_dada" => {
            let (memory, slot) = first_frame();
            codec(1, CodecOp::Free { memory: memory + 100, slot });
        }
        // Sin devolver huecos el decodificador deja de admitir: lo que sigue llegando sin esperar
        // se pasa de la ventana.
        "ventana" => {
            open(1);
            for _ in 0..4 {
                for i in 0..chunks.len() {
                    chunk(1, i);
                }
            }
        }
        "partes" => {
            open(1);
            codec(1, CodecOp::Chunk { number: 1, offset: 4, total: 8, key: true, data: Bytes(vec![0; 4]) });
        }
        // Parado por falta de huecos, con trozos en cola: los vaciados no llegan a contestarse.
        "vaciados" => {
            fill(2);
            for _ in 0..33 {
                codec(1, CodecOp::Flush {});
            }
        }
        // Un decodificador en nombre de una pagina que no es suya.
        "pagina_ajena" => {
            let op = CodecOp::Open { width: 0, height: 0, config: Bytes(Vec::new()) };
            send(&ToBrowser::Codec { page: page + 1000, doc, decoder: 1, op });
        }
        "tope" => {
            let data = {
                let (sps, pps) = (by_hand::sps_of(256, 144, 2), by_hand::pps());
                by_hand::annexb(&[&sps, &pps, &by_hand::slice(true, 0, None, 256 * 144, 90)])
            };
            let total = data.len() as u32;
            let mut frames = 0;
            let mut told = false;
            'all: for decoder in 1..=10u32 {
                open(decoder);
                for (i, part) in data.chunks(MAX_CODEC_PART).enumerate() {
                    codec(decoder, CodecOp::Chunk { number: 1, offset: (i * MAX_CODEC_PART) as u32, total, key: true, data: Bytes(part.to_vec()) });
                }
                codec(decoder, CodecOp::Flush {});
                loop {
                    match next() {
                        (of, CodecEvent::Frame { .. }) if of == decoder => frames += 1,
                        (of, CodecEvent::Flushed { .. }) if of == decoder => break,
                        (of, CodecEvent::Error { kind }) => {
                            say(format!("tope: {frames} con fotograma, el {of} con fallo {kind}"));
                            told = true;
                            break 'all;
                        }
                        _ => {}
                    }
                }
            }
            if !told {
                say(format!("tope: {frames} con fotograma y ningun fallo"));
            }
        }
        "abierto" => {
            fill(2);
            say("decodificando".into());
        }
        _ => {}
    }
    if !matches!(scenario.as_str(), "ajeno" | "abierto" | "tope") {
        say("sigo vivo".into());
    }
    loop {
        if let ToRenderer::Ping { seq } = recv() {
            send(&ToBrowser::Pong { seq });
        }
    }
}
