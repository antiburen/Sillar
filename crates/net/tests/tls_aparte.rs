//! [`Config::tls_apart`] con el TLS de Windows contra un servidor propio en 127.0.0.1: sus
//! conexiones ni reanudan la sesion TLS que dejaron otras ni dejan la suya para que la reanuden.
//! El servidor entrega un ticket y se mira si el ClientHello siguiente lo ofrece.
//! Windows confia en la CA de prueba solo dentro de este proceso (`set_test_root`).
#![forbid(unsafe_code)]
#![cfg(windows)]

use sillar_crypto::fachada::{self, Curve};
use sillar_net::*;
use sillar_sys::tls::set_test_root;
use sillar_tls::server::{self, Ca, Faults, Setup};
use sillar_url::{Site, Url};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, mpsc};
use std::time::Duration;

/// Si el ClientHello que espera en el socket (sin consumirlo) lleva `pre_shared_key`.
fn offers_a_session(s: &TcpStream) -> bool {
    let mut buf = vec![0; 5 + (1 << 14)];
    let mut want = 5;
    loop {
        let n = s.peek(&mut buf).unwrap();
        assert!(n > 0, "conexion cerrada antes del ClientHello");
        if n >= 5 {
            want = 5 + usize::from(u16::from_be_bytes([buf[3], buf[4]]));
        }
        if n >= want {
            break;
        }
        std::thread::yield_now();
    }
    let u16_at = |i: usize| usize::from(u16::from_be_bytes([buf[i], buf[i + 1]]));
    // Registro, cabecera del mensaje, version y aleatorio; luego tres vectores y las extensiones.
    let mut i = 5 + 4 + 2 + 32;
    i += 1 + usize::from(buf[i]);
    i += 2 + u16_at(i);
    i += 1 + usize::from(buf[i]);
    let end = i + 2 + u16_at(i);
    i += 2;
    while i < end {
        if u16_at(i) == 41 {
            return true;
        }
        i += 4 + u16_at(i + 2);
    }
    false
}

#[test]
fn a_client_apart_neither_resumes_nor_leaves_a_session() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    const DAY: i64 = 86_400;
    let ca = Ca::new();
    let key = fachada::ec_generate(Curve::P256).unwrap();
    let root = ca.certificate(now - DAY, now + 30 * DAY);
    let chain = vec![ca.issue(&key, &["127.0.0.1"], now - DAY, now + 30 * DAY), root.clone()];
    let setup = Setup {
        chain,
        key,
        suite: sillar_tls::CipherSuite::AES_128_GCM_SHA256,
        alpn: vec![b"http/1.1".to_vec()],
        faults: Faults { tickets: 1, ..Faults::default() },
        http_reply: Some(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_vec()),
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("https://{}/", listener.local_addr().unwrap())).unwrap();
    let (tx, offered) = mpsc::channel();
    let setup = Arc::new(setup);
    std::thread::spawn(move || {
        for tcp in listener.incoming() {
            let tcp = tcp.unwrap();
            tx.send(offers_a_session(&tcp)).unwrap();
            let setup = setup.clone();
            // Cada conexion en su hilo: dura lo que el cliente tarde en cerrarla.
            std::thread::spawn(move || server::serve(tcp, &setup));
        }
    });
    set_test_root(&root);
    let client = |tls_apart| {
        Client::new(Config { incognito: true, max_idle_connections: 0, read_timeout: Duration::from_secs(60), tls_apart, ..Config::default() }).unwrap()
    };
    let (browsing, apart, private) = (client(false), client(true), client(false));
    let get_under = |client: &Client, top: &str| {
        let mut request = Request::get(url.clone());
        request.top_level_site = Some(Site::from_url(&Url::parse(top).unwrap()));
        let mut fetch = client.fetch(request);
        loop {
            match fetch.recv() {
                Some(Event::Done { .. }) => break,
                Some(Event::Error(e)) => panic!("{e:?}"),
                Some(_) => {}
                None => panic!("la peticion se corto"),
            }
        }
        offered.recv().unwrap()
    };
    let get = |client: &Client| get_under(client, "https://a.example/");
    assert!(!get(&apart), "no habia ninguna sesion");
    assert!(!get(&browsing), "la conexion aparte dejo su sesion");
    assert!(get(&browsing), "sin reanudacion entre conexiones normales la prueba no dice nada");
    assert!(!get(&apart), "la conexion aparte reanuda la de la navegacion");
    assert!(!get(&apart), "la conexion aparte reanuda otra aparte");
    // Cada sitio de nivel superior y cada cliente, lo suyo.
    assert!(!get_under(&browsing, "https://b.example/"), "reanuda la sesion de otro sitio");
    assert!(get_under(&browsing, "https://b.example/"));
    assert!(!get(&private), "reanuda la sesion de otro cliente");
    assert!(get(&browsing));
    browsing.forget_tls_sessions();
    assert!(!get(&browsing), "reanuda una sesion olvidada");
}
