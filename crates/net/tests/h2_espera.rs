//! HTTP/2 con el TLS de Windows contra un servidor propio en 127.0.0.1: el hilo de la conexion
//! duerme mirando el socket, asi que lo que Schannel ya tenga leido de el no puede quedarse dentro.
//! Windows confia en la CA de prueba solo dentro de este proceso (`set_test_root`).
#![forbid(unsafe_code)]
#![cfg(windows)]

use sillar_crypto::fachada::{self, Curve};
use sillar_net::*;
use sillar_sys::tls::set_test_root;
use sillar_tls::server::{self, Ca, Faults, LEAF_SERIAL, OcspStatus, Setup};
use sillar_url::Url;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

const PIECES: usize = 200;

fn frame(kind: u8, flags: u8, stream: u32, payload: &[u8]) -> Vec<u8> {
    let mut f = (payload.len() as u32).to_be_bytes()[1..].to_vec();
    f.extend([kind, flags]);
    f.extend(stream.to_be_bytes());
    f.extend(payload);
    f
}

/// Contesta cada peticion con `PIECES` tramas, cada una en su registro TLS, y calla.
fn serve(mut s: server::Stream) {
    let mut preface = [0u8; 24];
    s.read_exact(&mut preface).unwrap();
    s.write_all(&frame(4, 0, 0, &[])).unwrap();
    loop {
        let mut head = [0u8; 9];
        if s.read_exact(&mut head).is_err() {
            break;
        }
        let mut payload = vec![0; u32::from_be_bytes([0, head[0], head[1], head[2]]) as usize];
        s.read_exact(&mut payload).unwrap();
        if head[3] == 1 {
            let id = u32::from_be_bytes([head[5], head[6], head[7], head[8]]);
            // `:status: 200`, de la tabla fija de HPACK.
            s.write_all(&frame(1, 4, id, &[0x88])).unwrap();
            for i in 0..PIECES {
                s.write_all(&frame(0, u8::from(i + 1 == PIECES), id, b"x")).unwrap();
            }
        }
    }
}

#[test]
fn nothing_stays_inside_schannel_while_the_connection_sleeps() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    const DAY: i64 = 86_400;
    let ca = Ca::new();
    let key = fachada::ec_generate(Curve::P256).unwrap();
    let root = ca.certificate(now - DAY, now + 30 * DAY);
    let chain = vec![ca.issue(&key, &["127.0.0.1"], now - DAY, now + 30 * DAY), root.clone()];
    let staple = Some(ca.ocsp_response(LEAF_SERIAL, OcspStatus::Good, now - 60, now + DAY));
    let setup = Setup {
        chain,
        key,
        suite: sillar_tls::CipherSuite::AES_128_GCM_SHA256,
        alpn: vec![b"h2".to_vec()],
        faults: Faults { staple, ..Faults::default() },
        http_reply: None,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("https://{}/", listener.local_addr().unwrap())).unwrap();
    // Una sola conexion: las peticiones siguientes van por ella.
    std::thread::spawn(move || serve(server::accept(listener.accept().unwrap().0, &setup).unwrap()));
    set_test_root(&root);
    let client = Client::new(Config { incognito: true, read_timeout: Duration::from_secs(60), ..Config::default() }).unwrap();
    for _ in 0..20 {
        let mut fetch = client.fetch(Request::get(url.clone()));
        let mut body = 0;
        loop {
            match fetch.recv() {
                Some(Event::Data(data)) => body += data.len(),
                Some(Event::Done { .. }) => break,
                Some(Event::Error(e)) => panic!("{e:?}"),
                Some(_) => {}
                None => panic!("acabo sin terminar"),
            }
        }
        assert_eq!(body, PIECES);
    }
}
