//! `VideoDecoder` frente a un renderer hostil, con el navegador y el proceso de medios reales en
//! sus sandbox.
//!
//! El mismo binario de prueba hace de renderer (`hostile_child_entry`, solo si lo lanzo
//! `sandbox::launch`) y habla el protocolo a mano. Se comprueba que lo que dice de un
//! decodificador que no tiene no hace nada, que devolver un hueco que no se le dio, pasarse de la
//! ventana de trozos o de vaciados y partir mal un trozo acaban con el, que no alcanza las paginas
//! de otro, y que al cerrar o congelar la pagina se suelta todo. Y de la reserva de secciones: que
//! una solo se vuelve a dar cuando la han soltado el renderer y el proceso de medios, en blanco, y
//! que sin soltar ninguna hay tope. Servidor solo en 127.0.0.1.
#![forbid(unsafe_code)]

use sillar::host::fonts::FontShare;
use sillar::host::media::MediaConfig;
use sillar::host::{GoneReason, HostConfig, NetContext, PageEvent, PageOptions, Processes, SiteKey};
use sillar::storage::LocalStorage;
use sillar_mediaproc::h264_by_hand as by_hand;
use sillar_net::{Client, Config, Request};
use sillar_protocol::codecs::{CodecEvent, CodecOp, MAX_CODEC_PART};
use sillar_protocol::media::codec_slot_len;
use sillar_protocol::{Bytes, ConsoleLevel, MAX_MSE_SHARED, MSE_CODEC_AAC, MediaEvent, MseFrame, MseOp, MseTrack, ToBrowser, ToRenderer};
use sillar_sys::ipc::{Peer, SharedAccess, SharedHandle, SharedMemory};
use sillar_sys::sandbox;
use sillar_url::Url;
use std::cell::RefCell;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn media_child_entry() {
    if sandbox::is_sandboxed_child() {
        sillar::media::child_entry();
    }
}

#[test]
fn gpu_child_entry() {
    if sandbox::is_sandboxed_child() {
        sillar::gpu::child_entry();
    }
}

#[test]
fn hostile_child_entry() {
    if sandbox::is_sandboxed_child() {
        hostile_main();
    }
}

const SCENARIO: &str = "SILLAR_HOSTIL_VIDEO";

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

/// Lo que ocupa la seccion de 2 huecos de 4096x2304: 27 MiB en la talla de 28.
const BIG: u64 = 28 << 20;

/// Los huecos de una pestana tienen tope: con imagenes de 4096x2304 (28 MiB en 2 huecos) caben
/// nueve decodificadores y el decimo falla, sin que los demas lo noten.
#[test]
fn a_tab_has_a_cap_of_frame_memory() {
    let mut p = start("tope");
    let page = open(&mut p, false);
    pump(&mut p, "tope", |p, _| said(p, page, "tope:"));
    let console = p.console(page).join("\n");
    assert!(console.contains("tope: 9 con fotograma, el 10 con fallo 3"), "{console}");
    assert_eq!(p.media.codec_use(), (9, 9 * BIG));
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
    assert_eq!(p.media.codec_use(), (18, 18 * BIG));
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

/// El aviso `number` al renderer de la prueba de que siga: un cambio de tamano de su pagina.
fn go(p: &mut Processes, page: u32, number: u32) {
    p.resize(page, 700 + number, 400, 1.0);
}

/// Espera a que la pagina diga `what` y el proceso de medios no escriba en ninguna seccion.
fn until_unmapped(p: &mut Processes, page: u32, what: &str) {
    pump(p, what, |p, _| said(p, page, what) && p.media.codec_pool().written == 0);
}

/// Cerradas las paginas, no queda ninguna seccion.
fn close_and_drop(mut p: Processes, pages: &[u32]) {
    for &page in pages {
        p.close_page(page);
    }
    pump(&mut p, "sin secciones", |p, _| p.media.codec_pool().sections == 0);
}

/// Soltar de otro decodificador, de otra pagina, de otro documento, una entrega que no es o la ya
/// soltada no hace nada; soltar la que el proceso de medios aun escribe no la deja dar a otro.
#[test]
fn a_section_is_free_only_when_its_owner_and_the_media_process_let_it_go() {
    let mut p = start("suelta");
    let page = open_as(&mut p, false, Some("http://uno.example/"));
    let other = open_as(&mut p, false, Some("http://uno.example/"));
    let held = |p: &Processes| {
        let u = p.media.codec_pool();
        (u.sections, u.free)
    };
    // Cerrado el primero y sin escribir: lo que no cuadraba no lo solto.
    until_unmapped(&mut p, page, "uno cerrado");
    assert_eq!(held(&p), (1, 0));
    go(&mut p, page, 1);
    // El segundo recibio la misma, con otra entrega, y la de antes ya no vale.
    until_unmapped(&mut p, page, "dos cerrado");
    assert_eq!(held(&p), (1, 0));
    go(&mut p, page, 2);
    // El tercero solto la suya sin cerrarse: el cuarto no la recibe.
    pump(&mut p, "escribe", |p, _| said(p, page, "escribe"));
    assert_eq!(held(&p), (2, 0));
    assert_eq!(p.media.codec_pool().written, 2);
    go(&mut p, page, 3);
    // Ya cerrado y sin escribirla, si queda libre.
    pump(&mut p, "libre", |p, _| p.media.codec_pool().free == 1);
    assert_eq!(held(&p), (2, 1));
    close_and_drop(p, &[page, other]);
}

/// Una seccion que se vuelve a dar llega en blanco: el renderer que guardo la manija no ve en ella
/// lo que hubo, ni el siguiente lo de antes.
#[test]
fn a_reused_section_comes_blank() {
    let mut p = start("borrado");
    let page = open(&mut p, false);
    until_unmapped(&mut p, page, "cerrado");
    assert_eq!(p.media.codec_pool().free, 1);
    go(&mut p, page, 1);
    pump(&mut p, "resto", |p, _| said(p, page, "resto"));
    let console = p.console(page).join("\n");
    assert!(console.contains("habia datos: true, resto 0"), "{console}");
    assert_eq!(p.media.codec_pool().sections, 1);
    close_and_drop(p, &[page]);
}

/// Abrir, recibir memoria y cerrar sin soltar ninguna, una y otra vez: el renderer acaba en su
/// tope de secciones distintas y no pasa de ahi.
#[test]
fn a_renderer_that_never_lets_go_reaches_its_cap() {
    let mut p = start("bucle");
    let page = open(&mut p, false);
    pump(&mut p, "bucle", |p, _| said(p, page, "bucle:"));
    let console = p.console(page).join("\n");
    assert!(console.contains("bucle: 27 con memoria y fallo 3"), "{console}");
    let u = p.media.codec_pool();
    assert_eq!((u.sections, u.bytes), (27, 27 * BIG));
    assert_eq!(p.media.codec_use(), (0, 0));
    close_and_drop(p, &[page]);
}

/// Un renderer que miente sobre las secciones con las muestras de un `MediaSource`: valores que no
/// son nada, tamanos que no son, una ya recogida, un reproductor que no existe y muchas de golpe.
/// Nada de eso llega al proceso de medios ni molesta al navegador, y una buena despues si llega.
#[cfg(windows)]
#[test]
fn sections_that_are_not_what_they_say_are_ignored() {
    let mut p = start("secciones");
    let page = open(&mut p, false);
    let evs = pump(&mut p, "secciones", |p, e| said(p, page, "secciones:") || e.iter().any(|e| matches!(e, PageEvent::Gone { .. })));
    assert_eq!(killed(&evs, page), None);
    let console = p.console(page).join("\n");
    assert!(console.contains("secciones: 1 pista desconocida, 2 muestra sin datos"), "{console}");
    assert_eq!(p.media.processes().len(), 1, "el proceso de medios sigue");
    p.close_page(page);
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

/// Una imagen de 4096x2304.
fn big_picture() -> Vec<u8> {
    let (sps, pps) = (by_hand::sps_of(256, 144, 2), by_hand::pps());
    by_hand::annexb(&[&sps, &pps, &by_hand::slice(true, 0, None, 256 * 144, 90)])
}

/// La manda entera a `decoder` y pide el vaciado.
fn send_big(codec: &impl Fn(u32, CodecOp), decoder: u32, data: &[u8]) {
    let total = data.len() as u32;
    for (i, part) in data.chunks(MAX_CODEC_PART).enumerate() {
        codec(decoder, CodecOp::Chunk { number: 1, offset: (i * MAX_CODEC_PART) as u32, total, key: true, data: Bytes(part.to_vec()) });
    }
    codec(decoder, CodecOp::Flush {});
}

fn hostile_main() -> ! {
    if sandbox::verify_current().is_err() {
        std::process::exit(2);
    }
    let chan = sandbox::child_channel(sillar::renderer::channel_limits()).unwrap();
    let scenario = std::env::var(SCENARIO).unwrap_or_default();
    let send = |m: &ToBrowser| chan.send(&m.encode()).is_ok();
    let recv = || match chan.recv() {
        Ok(b) => match ToRenderer::decode(&b) {
            Ok(m) => m,
            Err(_) => std::process::exit(7),
        },
        Err(_) => std::process::exit(0),
    };
    send(&ToBrowser::Hello { version: sillar_protocol::PROTOCOL_VERSION });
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
    // Lo que se ha mapeado, con su entrega: este renderer no cierra ninguna manija.
    let kept = RefCell::new(Vec::<(u32, SharedMemory)>::new());
    // El siguiente aviso de un decodificador; la memoria que llegue se abre (y se comprueba).
    let next = || loop {
        match recv() {
            ToRenderer::Ping { seq } => {
                send(&ToBrowser::Pong { seq });
            }
            ToRenderer::Codec { decoder, event, .. } => {
                if let CodecEvent::Memory { section, handle, len, .. } = event {
                    let shm = SharedMemory::open_received(SharedHandle(handle), len as usize, SharedAccess::ReadOnly).unwrap();
                    kept.borrow_mut().push((section, shm));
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
    let release = |page: u32, doc: u64, decoder: u32, section: u32| {
        send(&ToBrowser::Codec { page, doc, decoder, op: CodecOp::Release { section } });
    };
    // Un trozo en `decoder` recien abierto: la entrega de su memoria, con el fotograma ya en ella.
    let one_frame = |decoder: u32| {
        open(decoder);
        chunk(decoder, 0);
        codec(decoder, CodecOp::Flush {});
        loop {
            match next() {
                (of, CodecEvent::Frame { .. }) if of == decoder => break kept.borrow().last().unwrap().0,
                (of, CodecEvent::Error { .. }) if of == decoder => std::process::exit(5),
                _ => {}
            }
        }
    };
    // Espera al `go` numero `number` de la prueba.
    let wait_go = |number: u32| loop {
        match recv() {
            ToRenderer::Ping { seq } => {
                send(&ToBrowser::Pong { seq });
            }
            ToRenderer::Resize { width, .. } if width == 700 + number => break,
            _ => {}
        }
    };
    match scenario.as_str() {
        "secciones" => {
            let mse = |player: u32, op: MseOp| {
                send(&ToBrowser::MediaMse { page, player, op });
            };
            let section = |len: usize| {
                let memory = SharedMemory::create(len).unwrap();
                memory.share_with(Peer::this_process(), SharedAccess::ReadOnly).unwrap().0
            };
            let shared = |player: u32, section: u64, len: usize| mse(player, MseOp::Shared { track: 1, section, len: len as u32 });
            let frame = |player: u32, track: u32, size: u32| {
                let frame = MseFrame { pts: 0, dts: 0, duration: 200_000, size, key: true, discard: 0 };
                mse(player, MseOp::Frames { track, frames: vec![frame] });
            };
            for player in [1, 2] {
                send(&ToBrowser::MediaOpenMse { page, doc, player });
                let aac = MseTrack { id: 1, video: false, codec: MSE_CODEC_AAC, a: 48_000, b: 2, config: Bytes(vec![0x11, 0x90]), par_h: 1, par_v: 1 };
                mse(player, MseOp::Tracks { tracks: vec![aac] });
            }
            // El 1 recibe una buena, y otra vez la misma ya recogida; el 2, solo mentiras. Cada
            // reproductor recoge en su hilo: un mismo valor a los dos seria del que llegara antes.
            let good = section(300_000);
            shared(1, good, 300_000);
            shared(1, good, 300_000);
            for value in [0, 3, 0x7fff_fff0, u64::from(u32::MAX), u64::MAX, u64::MAX - 1] {
                shared(2, value, 4096);
            }
            shared(2, section(1 << 20), 4096);
            shared(2, section(4096), 1 << 20);
            shared(99, section(4096), 4096);
            for _ in 0..200 {
                shared(2, 0x7fff_fff0, MAX_MSE_SHARED);
            }
            // Si la buena no hubiera llegado, al 1 le faltarian los datos antes que la pista.
            frame(1, 1, 300_000);
            frame(1, 9, 1);
            // Si algo de lo falso hubiera llegado al 2, tendria el byte.
            frame(2, 1, 1);
            let mut errors = Vec::new();
            while errors.len() < 2 {
                match recv() {
                    ToRenderer::Ping { seq } => {
                        send(&ToBrowser::Pong { seq });
                    }
                    ToRenderer::MediaEvent { player, event: MediaEvent::Error { message, .. }, .. } => errors.push(format!("{player} {message}")),
                    _ => {}
                }
            }
            errors.sort();
            say(format!("secciones: {}", errors.join(", ")));
        }
        "suelta" => {
            // La otra pagina de este mismo renderer y su documento.
            let mut other = 0;
            let other_doc = loop {
                match recv() {
                    ToRenderer::CreatePage { page: p, .. } => other = p,
                    ToRenderer::LoadDocument { doc, .. } if other != 0 => break doc,
                    _ => {}
                }
            };
            let s1 = one_frame(1);
            release(page, doc, 2, s1);
            release(other, other_doc, 1, s1);
            release(page, doc + 1000, 1, s1);
            release(page, doc, 1, s1 + 1000);
            codec(1, CodecOp::Close {});
            say("uno cerrado".into());
            wait_go(1);
            // Tras cerrar vale, y repetido no hace nada.
            release(page, doc, 1, s1);
            release(page, doc, 1, s1);
            let s2 = one_frame(2);
            // La entrega anterior ya no es de nadie.
            release(page, doc, 1, s1);
            release(page, doc, 2, s1);
            release(page, doc, 1, s2);
            codec(2, CodecOp::Close {});
            say("dos cerrado".into());
            wait_go(2);
            release(page, doc, 2, s2);
            let s3 = one_frame(3);
            release(page, doc, 3, s3);
            one_frame(4);
            say("escribe".into());
            wait_go(3);
            codec(3, CodecOp::Close {});
        }
        "borrado" => {
            open(1);
            chunk(1, 0);
            chunk(1, 1);
            codec(1, CodecOp::Flush {});
            while !matches!(next().1, CodecEvent::Flushed { .. }) {}
            // El hueco 1 de la seccion `section`, por la ultima entrega: cuantos bytes no son cero.
            let dirty = |section: u32| {
                let mut b = vec![0; codec_slot_len(64, 64)];
                kept.borrow().iter().rfind(|k| k.0 == section).unwrap().1.read(b.len(), &mut b).unwrap();
                b.iter().filter(|&&x| x != 0).count()
            };
            let s1 = kept.borrow().last().unwrap().0;
            let before = dirty(s1) > 0;
            release(page, doc, 1, s1);
            codec(1, CodecOp::Close {});
            say("cerrado".into());
            wait_go(1);
            let s2 = one_frame(2);
            say(format!("habia datos: {before}, resto {}", dirty(s2)));
        }
        "bucle" => {
            let data = big_picture();
            let mut with_memory = 0;
            loop {
                open(1);
                send_big(&codec, 1, &data);
                let kind = loop {
                    match next() {
                        (1, CodecEvent::Frame { .. }) => break 0,
                        (1, CodecEvent::Error { kind }) => break kind,
                        _ => {}
                    }
                };
                if kind != 0 || with_memory == 40 {
                    say(format!("bucle: {with_memory} con memoria y fallo {kind}"));
                    break;
                }
                with_memory += 1;
                codec(1, CodecOp::Close {});
            }
        }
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
            let data = big_picture();
            let mut frames = 0;
            let mut told = false;
            'all: for decoder in 1..=10u32 {
                open(decoder);
                send_big(&codec, decoder, &data);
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
    if !matches!(scenario.as_str(), "ajeno" | "abierto" | "tope" | "suelta" | "borrado" | "bucle") {
        say("sigo vivo".into());
    }
    loop {
        if let ToRenderer::Ping { seq } = recv() {
            send(&ToBrowser::Pong { seq });
        }
    }
}
