//! La cadena propia (la de Linux) a traves de `sillar-net`, contra el servidor de prueba de
//! `sillar-tls` en 127.0.0.1 con una CA fabricada aqui como unica raiz.
#![forbid(unsafe_code)]

use sillar_crypto::fachada::{self, Curve};
use sillar_net::*;
use sillar_tls::server::{self, Ca, Faults, LEAF_SERIAL, OcspStatus, Setup};
use sillar_url::Url;
use std::net::TcpListener;
use std::sync::OnceLock;
use std::time::Duration;

const REPLY: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
const DAY: i64 = 86_400;

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

/// La CA de todo el binario (las raices de prueba son globales).
fn ca() -> &'static Ca {
    static CA: OnceLock<Ca> = OnceLock::new();
    CA.get_or_init(|| {
        let ca = Ca::new();
        test_tls_anchors(Some(vec![ca.certificate(now() - DAY, now() + 30 * DAY)]));
        ca
    })
}

/// Una peticion a un servidor nuevo cuya hoja emite `issuer` para `names` entre `from` y `to`.
fn get(issuer: &Ca, names: &[&str], from: i64, to: i64, staple: Option<OcspStatus>) -> Result<ResponseHead, NetError> {
    let trusted = ca();
    let key = fachada::ec_generate(Curve::P256).unwrap();
    let chain = vec![issuer.issue(&key, names, from, to)];
    let staple = staple.map(|s| trusted.ocsp_response(LEAF_SERIAL, s, now() - 60, now() + DAY));
    let setup = Setup {
        chain,
        key,
        suite: sillar_tls::CipherSuite::AES_128_GCM_SHA256,
        alpn: vec![b"http/1.1".to_vec()],
        faults: Faults { staple, ..Faults::default() },
        http_reply: Some(REPLY.to_vec()),
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        if let Ok((s, _)) = listener.accept() {
            let _ = server::serve(s, &setup);
        }
    });
    let client =
        Client::new(Config { own_tls13: true, response_timeout: Duration::from_secs(60), read_timeout: Duration::from_secs(60), ..Config::default() }).unwrap();
    client.fetch(Request::navigate(Url::parse(&format!("https://{addr}/")).unwrap())).collect().map(|(head, _, _)| head)
}

fn refused(r: Result<ResponseHead, NetError>) -> (CertErrorKind, Option<String>) {
    match r {
        Err(NetError::Certificate { kind, cert }) => (kind, cert.map(|c| c.subject)),
        other => panic!("{:?}", other.map(|h| h.status)),
    }
}

#[test]
fn la_cadena_propia_acepta_y_da_los_datos() {
    for (staple, checked) in [(None, false), (Some(OcspStatus::Good), true), (Some(OcspStatus::Unknown), false)] {
        let head = get(ca(), &["127.0.0.1"], now() - DAY, now() + DAY, staple).unwrap();
        assert_eq!(head.status, 200);
        let tls = head.security.tls.as_ref().unwrap();
        assert_eq!(tls.revocation_checked, checked, "{staple:?}");
        // La cadena validada: la hoja y la raiz, que el servidor no envio.
        let names: Vec<_> = tls.chain.iter().map(|c| (c.subject.as_str(), c.issuer.as_str())).collect();
        assert_eq!(names, [("CN=127.0.0.1", "CN=CA de prueba"), ("CN=CA de prueba", "CN=CA de prueba")]);
    }
}

#[test]
fn cada_rechazo_llega_con_su_tipo() {
    let leaf = Some("CN=127.0.0.1".to_string());
    let other = Ca::new();
    let r = get(&other, &["127.0.0.1"], now() - DAY, now() + DAY, None);
    assert_eq!(refused(r), (CertErrorKind::UntrustedRoot, leaf.clone()));
    let r = get(ca(), &["127.0.0.1"], now() - 10 * DAY, now() - DAY, None);
    assert_eq!(refused(r), (CertErrorKind::Expired, leaf.clone()));
    let r = get(ca(), &["127.0.0.2"], now() - DAY, now() + DAY, None);
    assert_eq!(refused(r).0, CertErrorKind::NameMismatch);
    let r = get(ca(), &["127.0.0.1"], now() - DAY, now() + DAY, Some(OcspStatus::Revoked));
    assert_eq!(refused(r), (CertErrorKind::Revoked, leaf));
}
