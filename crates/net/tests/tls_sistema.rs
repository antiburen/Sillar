//! Sin TLS del sistema (Linux): HTTPS va por el TLS propio aunque `own_tls13` este apagado, y la
//! cadena se valida con las raices de la distribucion, donde la CA de prueba no esta.
#![forbid(unsafe_code)]
#![cfg(target_os = "linux")]

use sillar_crypto::fachada::{self, Curve};
use sillar_net::*;
use sillar_tls::server::{self, Ca, Faults, Setup};
use sillar_url::Url;
use std::net::TcpListener;

fn get(faults: Faults) -> NetError {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let ca = Ca::new();
    let key = fachada::ec_generate(Curve::P256).unwrap();
    let chain = vec![ca.issue(&key, &["127.0.0.1"], now - 86_400, now + 86_400), ca.certificate(now - 86_400, now + 86_400)];
    let setup = Setup { chain, key, suite: sillar_tls::CipherSuite::AES_128_GCM_SHA256, alpn: vec![b"http/1.1".to_vec()], faults, http_reply: None };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        if let Ok((s, _)) = listener.accept() {
            let _ = server::serve(s, &setup);
        }
    });
    let config = Config::default();
    assert!(!config.own_tls13);
    let client = Client::new(config).unwrap();
    match client.fetch(Request::navigate(Url::parse(&format!("https://{addr}/")).unwrap())).collect() {
        Err(e) => e,
        Ok((head, ..)) => panic!("aceptada: {}", head.status),
    }
}

#[test]
fn una_ca_que_no_es_del_sistema_no_entra() {
    // Aunque el servidor la envie.
    match get(Faults::default()) {
        NetError::Certificate { kind: CertErrorKind::UntrustedRoot, cert: Some(c) } => assert_eq!(c.subject, "CN=127.0.0.1"),
        e => panic!("{e:?}"),
    }
}

#[test]
fn un_servidor_de_tls_1_2_no_se_abre() {
    let e = get(Faults { tls12: Some(false), ..Faults::default() });
    assert!(matches!(&e, NetError::Protocol(m) if m.contains("TLS 1.3")), "{e:?}");
}
