//! Las reglas de las CA publicas a traves de `sillar-net`: la fecha de desconfianza y los SCT que
//! llegan por la extension de TLS, contra el servidor de prueba de `sillar-tls` en 127.0.0.1 con una
//! CA y unos registros fabricados aqui.
#![forbid(unsafe_code)]

use sillar_crypto::der;
use sillar_crypto::fachada::{self, Curve};
use sillar_crypto::prim::Sha256;
use sillar_crypto::x509::chain::TrustAnchors;
use sillar_crypto::x509::ct::{CtLog, CtLogs, LogState};
use sillar_net::*;
use sillar_tls::server::{self, Ca, Faults, Setup};
use sillar_url::Url;
use std::borrow::Cow;
use std::net::TcpListener;
use std::sync::Mutex;
use std::time::Duration;

const REPLY: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
const DAY: i64 = 86_400;

/// Las anclas de prueba son del proceso: una prueba cada vez.
static ONE: Mutex<()> = Mutex::new(());

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

/// Un registro de prueba.
struct Log {
    key: fachada::EcPrivate,
}

impl Log {
    fn new() -> Log {
        Log { key: fachada::ec_generate(Curve::P256).unwrap() }
    }

    fn spki(&self) -> Vec<u8> {
        const P256: &[u8] = &[0x30, 0x59, 0x30, 0x13, 6, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1, 6, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1, 7, 3, 0x42, 0, 4];
        [P256, &self.key.x, &self.key.y].concat()
    }

    /// Un SCT sobre `leaf` (RFC 6962, 3.2, entrada `x509_entry`).
    fn sct(&self, leaf: &[u8]) -> Vec<u8> {
        let time = ((now() - 60) as u64 * 1000).to_be_bytes();
        let signed = [&[0, 0][..], &time, &[0, 0], &(leaf.len() as u32).to_be_bytes()[1..], leaf, &[0, 0]].concat();
        let raw = fachada::ecdsa_sign(Curve::P256, &self.key, &Sha256::digest(&signed)).unwrap();
        let (mut body, mut signature) = (Vec::new(), Vec::new());
        der::uint(&raw[..32], &mut body);
        der::uint(&raw[32..], &mut body);
        der::tlv(der::SEQUENCE, &body, &mut signature);
        let id = Sha256::digest(&self.spki());
        [&[0][..], &id, &time, &[0, 0, 4, 3], &(signature.len() as u16).to_be_bytes(), &signature].concat()
    }
}

fn list(scts: &[Vec<u8>]) -> Vec<u8> {
    let sized = |d: &[u8]| [&(d.len() as u16).to_be_bytes()[..], d].concat();
    sized(&scts.iter().flat_map(|s| sized(s)).collect::<Vec<_>>())
}

/// Las anclas: la CA como publica, con su fecha y con esos registros.
fn trust(ca: &Ca, distrust_after: Option<i64>, logs: &[&Log]) {
    let mut anchors = TrustAnchors::new();
    assert!(anchors.add_public(Cow::Owned(ca.certificate(now() - DAY, now() + 30 * DAY)), distrust_after));
    if !logs.is_empty() {
        let logs = logs.iter().enumerate().map(|(i, l)| CtLog { spki: l.spki(), operator: i.to_string(), state: LogState::Current }).collect();
        anchors.set_ct_logs(CtLogs::new(logs).unwrap());
    }
    test_tls_trust(Some(anchors));
}

/// Una peticion a un servidor nuevo con una hoja de `ca` emitida ayer, que acompana los SCT de esos
/// registros. `Ok`, el estado HTTP; `Err`, el motivo del rechazo.
fn get(ca: &Ca, logged_in: &[&Log]) -> Result<u16, CertErrorKind> {
    let key = fachada::ec_generate(Curve::P256).unwrap();
    let leaf = ca.issue(&key, &["127.0.0.1"], now() - DAY, now() + DAY);
    let scts = (!logged_in.is_empty()).then(|| list(&logged_in.iter().map(|l| l.sct(&leaf)).collect::<Vec<_>>()));
    let setup = Setup {
        chain: vec![leaf],
        key,
        suite: sillar_tls::CipherSuite::AES_128_GCM_SHA256,
        alpn: vec![b"http/1.1".to_vec()],
        faults: Faults { scts, ..Faults::default() },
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
    match client.fetch(Request::navigate(Url::parse(&format!("https://{addr}/")).unwrap())).collect() {
        Ok((head, _, _)) => Ok(head.status),
        Err(NetError::Certificate { kind, cert }) => {
            assert_eq!(cert.map(|c| c.subject).as_deref(), Some("CN=127.0.0.1"));
            Err(kind)
        }
        Err(other) => panic!("{other:?}"),
    }
}

#[test]
fn la_fecha_de_desconfianza_llega_como_su_error() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let ca = Ca::new();
    trust(&ca, Some(now()), &[]);
    assert_eq!(get(&ca, &[]), Ok(200));
    trust(&ca, Some(now() - 5 * DAY), &[]);
    assert_eq!(get(&ca, &[]), Err(CertErrorKind::Distrusted));
    test_tls_trust(None);
}

#[test]
fn los_sct_se_piden_y_se_comprueban_con_lista_de_registros() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let ca = Ca::new();
    let (a, b) = (Log::new(), Log::new());
    trust(&ca, None, &[&a, &b]);
    assert_eq!(get(&ca, &[&a, &b]), Ok(200));
    assert_eq!(get(&ca, &[&a]), Err(CertErrorKind::CtRequired));
    assert_eq!(get(&ca, &[]), Err(CertErrorKind::CtRequired));
    // Sin lista no se exige, mande lo que mande el servidor (que solo los envia si se le piden).
    trust(&ca, None, &[]);
    assert_eq!(get(&ca, &[]), Ok(200));
    assert_eq!(get(&ca, &[&a]), Ok(200));
    test_tls_trust(None);
}
