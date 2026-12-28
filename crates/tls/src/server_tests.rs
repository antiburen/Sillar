//! El cliente contra el servidor de prueba en 127.0.0.1: interoperabilidad con cada suite y grupo,
//! y defensa frente a un servidor que se porta mal.

use std::io::{self, Read, Write};
use std::sync::Arc;

use crate::client::{Client, ClientConfig};
use crate::error::{Alert, CertError, Error};
use crate::record::{ALERT, APPLICATION_DATA, HANDSHAKE};
use crate::server::{Ca, CaVerifier, Faults, Setup, Step, connect, spawn};
use crate::{CertVerifier, CipherSuite, NamedGroup, TlsStream, VerifiedChain};
use sillar_crypto::fachada::{self as sys, Curve};

/// Hora fija de las pruebas (2026-06-01) y validez del certificado alrededor.
const NOW: i64 = 1_780_272_000;

struct Env {
    ca: Ca,
}

fn env() -> Env {
    Env { ca: Ca::new() }
}

impl Env {
    fn setup(&self, faults: Faults) -> Setup {
        let key = sys::ec_generate(Curve::P256).unwrap();
        let cert = self.ca.issue(&key, &["prueba.test"], NOW - 86_400, NOW + 30 * 86_400);
        Setup { chain: vec![cert], key, suite: CipherSuite::AES_128_GCM_SHA256, alpn: vec![b"h2".to_vec(), b"http/1.1".to_vec()], faults, http_reply: None }
    }

    fn config(&self) -> ClientConfig {
        let mut c = ClientConfig::new(Arc::new(CaVerifier(self.ca.public())));
        c.alpn = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        c.now = Some(NOW);
        c
    }
}

/// Handshake, eco de un mensaje y cierre; devuelve la informacion de la conexion.
fn round_trip(cfg: ClientConfig, setup: Setup, msg: &[u8]) -> crate::ConnectionInfo {
    let (addr, h) = spawn(setup);
    let mut s = TlsStream::connect(connect(addr), Arc::new(cfg), "prueba.test").unwrap();
    let info = s.info().unwrap().clone();
    s.write_all(msg).unwrap();
    // El servidor devuelve cada registro con `eco:` delante.
    let mut want = Vec::new();
    for c in msg.chunks(crate::MAX_PLAINTEXT) {
        want.extend_from_slice(b"eco:");
        want.extend_from_slice(c);
    }
    let mut got = vec![0u8; want.len()];
    s.read_exact(&mut got).unwrap();
    assert_eq!(got, want);
    s.shutdown().unwrap();
    let mut rest = Vec::new();
    s.read_to_end(&mut rest).unwrap();
    assert!(rest.is_empty());
    assert_eq!(h.join().unwrap().unwrap(), msg);
    info
}

/// Handshake que tiene que fallar; devuelve el error del cliente.
fn failing(cfg: ClientConfig, setup: Setup) -> Error {
    let (addr, h) = spawn(setup);
    let r = TlsStream::connect(connect(addr), Arc::new(cfg), "prueba.test");
    let _ = h.join();
    match r {
        Ok(_) => panic!("el handshake no fallo"),
        Err(e) => e,
    }
}

#[test]
fn local_cada_suite() {
    let e = env();
    for suite in [CipherSuite::AES_128_GCM_SHA256, CipherSuite::AES_256_GCM_SHA384, CipherSuite::CHACHA20_POLY1305_SHA256] {
        let mut st = e.setup(Faults::default());
        st.suite = suite;
        let info = round_trip(e.config(), st, b"hola");
        assert_eq!(info.cipher_suite, suite);
        assert_eq!(info.alpn.as_deref(), Some(&b"h2"[..]));
        assert_eq!(info.signature_scheme, 0x0403);
        assert_eq!(info.peer_chain.len(), 1);
    }
}

/// Un verificador que anota la respuesta grapada que le llega.
struct Stapled(CaVerifier, std::sync::Mutex<Vec<Option<Vec<u8>>>>);

impl CertVerifier for Stapled {
    fn verify(&self, server_name: &str, chain: &[Vec<u8>], now: i64) -> Result<VerifiedChain, CertError> {
        self.0.verify(server_name, chain, now)
    }

    fn verify_stapled(&self, server_name: &str, chain: &[Vec<u8>], now: i64, ocsp: Option<&[u8]>) -> Result<VerifiedChain, CertError> {
        self.1.lock().unwrap().push(ocsp.map(<[u8]>::to_vec));
        self.verify(server_name, chain, now)
    }
}

#[test]
fn local_ocsp_grapado_llega_al_verificador_solo_si_se_pide() {
    let e = env();
    let response = vec![0x30, 0x03, 0x0A, 0x01, 0x00];
    for ask in [false, true] {
        let seen = Arc::new(Stapled(CaVerifier(e.ca.public()), Default::default()));
        let mut cfg = e.config();
        cfg.verifier = seen.clone();
        cfg.ocsp_stapling = ask;
        let mut setup = e.setup(Faults { staple: Some(response.clone()), ..Faults::default() });
        // Con otro certificado detras, sin respuesta propia: cuenta la de la hoja.
        setup.chain.push(setup.chain[0].clone());
        round_trip(cfg, setup, b"x");
        assert_eq!(*seen.1.lock().unwrap(), vec![ask.then(|| response.clone())]);
    }
}

#[test]
fn local_retry_a_p256_y_sin_compat() {
    let e = env();
    let info = round_trip(e.config(), e.setup(Faults { retry_group: Some(0x17), ..Faults::default() }), b"x");
    assert_eq!(info.group, NamedGroup::SECP256R1);
    let mut cfg = e.config();
    cfg.compat_mode = false;
    round_trip(cfg, e.setup(Faults::default()), b"y");
}

/// Cada Windows pone primero la clave que quiere: el servidor pide otra si no entiende ninguna.
#[test]
fn local_clave_de_un_grupo_que_el_servidor_no_entiende() {
    let e = env();
    let mut cfg = e.config();
    cfg.groups = vec![NamedGroup::SECP384R1, NamedGroup::X25519, NamedGroup::SECP256R1];
    let info = round_trip(cfg, e.setup(Faults::default()), b"z");
    assert_eq!(info.group, NamedGroup::SECP256R1);
}

#[test]
fn local_mensaje_grande_y_byte_a_byte() {
    let e = env();
    let big: Vec<u8> = (0..70_000u32).map(|i| i as u8).collect();
    round_trip(e.config(), e.setup(Faults { byte_by_byte: true, ..Faults::default() }), &big);
}

#[test]
fn local_peticion_de_certificado() {
    let e = env();
    round_trip(e.config(), e.setup(Faults { request_cert: true, ..Faults::default() }), b"sin certificado");
}

#[test]
fn local_tickets_y_key_update() {
    let e = env();
    round_trip(e.config(), e.setup(Faults { tickets: 3, key_updates: 2, ..Faults::default() }), b"tras renovar");
}

#[test]
fn local_demasiados_mensajes_sin_datos() {
    let e = env();
    let (addr, h) = spawn(e.setup(Faults { tickets: crate::MAX_NOISE + 1, ..Faults::default() }));
    let mut s = TlsStream::connect(connect(addr), Arc::new(e.config()), "prueba.test").unwrap();
    let mut b = [0u8; 8];
    let err = s.read(&mut b).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{err}");
    drop(s);
    let _ = h.join();
}

#[test]
fn local_registro_demasiado_largo_y_ccs_tardio() {
    let e = env();
    for faults in [Faults { oversize_record: true, ..Faults::default() }, Faults { late_ccs: true, ..Faults::default() }] {
        let (addr, h) = spawn(e.setup(faults));
        let mut s = TlsStream::connect(connect(addr), Arc::new(e.config()), "prueba.test").unwrap();
        let mut b = [0u8; 8];
        assert!(s.read(&mut b).is_err());
        drop(s);
        let _ = h.join();
    }
}

/// Comprueba el error esperado de un caso.
type Expect = fn(&Error) -> bool;

#[test]
fn local_servidor_hostil_en_el_handshake() {
    let e = env();
    let cases: Vec<(Faults, Expect)> = vec![
        (Faults { bad_signature: true, ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::DECRYPT_ERROR)),
        (Faults { bad_finished: true, ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::DECRYPT_ERROR)),
        (Faults { unoffered_extension: true, ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::UNSUPPORTED_EXTENSION)),
        (Faults { alpn_override: Some(b"spdy/3".to_vec()), ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::ILLEGAL_PARAMETER)),
        (Faults { retry_group: Some(0x17), second_retry: true, ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::UNEXPECTED_MESSAGE)),
        // Pedir en el HelloRetryRequest el grupo que ya se envio.
        (Faults { retry_group: Some(0x1d), ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::ILLEGAL_PARAMETER)),
        // Una suite de TLS 1.2 (ofrecida solo para que contesten los servidores de TLS 1.2) en un ServerHello de 1.3.
        (Faults { hello_suite: Some(0xc02f), ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::ILLEGAL_PARAMETER)),
        (Faults { tls12: Some(false), ..Faults::default() }, |e| matches!(e, Error::Tls12Only)),
        (Faults { tls12: Some(true), ..Faults::default() }, |e| matches!(e, Error::Downgrade)),
        (Faults { close_after_hello: true, ..Faults::default() }, |e| matches!(e, Error::UnexpectedEof)),
        // Vuelta a Schannel solo con la alerta sin cifrar al primer ClientHello o un ServerHello de
        // TLS 1.2 sin HelloRetryRequest; en cualquier otro momento es un error definitivo.
        (Faults { alert_instead_of_hello: Some(70), ..Faults::default() }, |e| matches!(e, Error::VersionRefused)),
        (Faults { alert_instead_of_hello: Some(0), ..Faults::default() }, |e| matches!(e, Error::UnexpectedEof)),
        (Faults { retry_group: Some(0x17), alert_after_retry: Some(70), ..Faults::default() }, |e| matches!(e, Error::PeerAlert(Alert::PROTOCOL_VERSION))),
        (Faults { retry_group: Some(0x17), tls12_after_retry: true, ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::ILLEGAL_PARAMETER)),
        (Faults { alert_after_certificate: Some(70), ..Faults::default() }, |e| matches!(e, Error::PeerAlert(Alert::PROTOCOL_VERSION))),
        (Faults { bad_session_id: true, ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::ILLEGAL_PARAMETER)),
        (Faults { double_ccs: true, ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::UNEXPECTED_MESSAGE)),
        (Faults { trailing_after_hello: true, ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::UNEXPECTED_MESSAGE)),
        (Faults { trailing_after_finished: true, ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::UNEXPECTED_MESSAGE)),
        (Faults { empty_handshake_record: true, ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::UNEXPECTED_MESSAGE)),
        // record_size_limit no se ofrece: aunque el cliente la sepa leer, no se admite.
        (Faults { ee_extra: Some((28, vec![0x40, 0])), ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::UNSUPPORTED_EXTENSION)),
        // La suite del ServerHello tiene que ser la del HelloRetryRequest.
        (Faults { retry_group: Some(0x17), hello_suite: Some(0x1302), ..Faults::default() }, |e| e.alert_to_send() == Some(Alert::ILLEGAL_PARAMETER)),
        // Dos mensajes de 128 KiB pasan de los 256 KiB del handshake (antes de leer el segundo).
        (Faults { certificate_len: Some(crate::MAX_MESSAGE), certificate_verify_len: Some(crate::MAX_MESSAGE), ..Faults::default() }, |e| {
            e.alert_to_send() == Some(Alert::ILLEGAL_PARAMETER)
        }),
    ];
    for (i, (f, ok)) in cases.into_iter().enumerate() {
        let err = failing(e.config(), e.setup(f));
        assert!(ok(&err), "caso {i}: {err:?}");
    }
}

#[test]
fn local_certificados_rechazados() {
    let e = env();
    // Otro nombre.
    let mut st = e.setup(Faults::default());
    let key = sys::ec_generate(Curve::P256).unwrap();
    st.chain = vec![e.ca.issue(&key, &["otro.test"], NOW - 86_400, NOW + 86_400)];
    st.key = key;
    assert!(matches!(failing(e.config(), st), Error::Certificate(CertError::NameMismatch)));
    // Caducado.
    let mut st = e.setup(Faults::default());
    let key = sys::ec_generate(Curve::P256).unwrap();
    st.chain = vec![e.ca.issue(&key, &["prueba.test"], NOW - 10 * 86_400, NOW - 86_400)];
    st.key = key;
    assert!(matches!(failing(e.config(), st), Error::Certificate(CertError::Expired)));
    // Otra CA.
    let other = Ca::new();
    let mut st = e.setup(Faults::default());
    let key = sys::ec_generate(Curve::P256).unwrap();
    st.chain = vec![other.issue(&key, &["prueba.test"], NOW - 86_400, NOW + 86_400)];
    st.key = key;
    let err = failing(e.config(), st);
    assert!(matches!(err, Error::Certificate(CertError::UntrustedRoot)));
    assert_eq!(err.alert_to_send(), Some(Alert::UNKNOWN_CA));
}

/// Transporte en memoria que devuelve `TimedOut` cada pocos bytes: la lectura se reanuda sin perder
/// nada, como en el bucle de HTTP/2.
struct Choppy {
    inner: std::net::TcpStream,
    tick: u32,
}

impl Read for Choppy {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.tick += 1;
        if self.tick.is_multiple_of(2) {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "plazo"));
        }
        let n = buf.len().min(3);
        self.inner.read(&mut buf[..n])
    }
}

impl Write for Choppy {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.inner.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[test]
fn local_lecturas_reanudables_tras_plazo() {
    let e = env();
    let (addr, h) = spawn(e.setup(Faults::default()));
    let conn = Client::new(Arc::new(e.config()), "prueba.test").unwrap();
    // En el handshake el plazo es un error; aqui se hace con el socket normal y luego se trocea.
    let tcp = connect(addr);
    let s = TlsStream::handshake(tcp, conn).unwrap();
    let TlsStream { conn, io, buf, info, write_broken, unclean_eof } = s;
    let mut s = TlsStream { conn, io: Choppy { inner: io, tick: 0 }, buf, info, write_broken, unclean_eof };
    let msg = vec![b'z'; 5000];
    s.write_all(&msg).unwrap();
    let mut got = Vec::new();
    let mut b = [0u8; 700];
    let mut timeouts = 0;
    while got.len() < msg.len() + 4 {
        match s.read(&mut b) {
            Ok(n) => {
                assert!(n > 0);
                got.extend_from_slice(&b[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::TimedOut => timeouts += 1,
            Err(e) => panic!("{e}"),
        }
    }
    assert!(timeouts > 0);
    assert_eq!(&got[..4], b"eco:");
    assert_eq!(&got[4..], &msg[..]);
    s.shutdown().unwrap();
    assert_eq!(h.join().unwrap().unwrap(), msg);
}

#[test]
fn sni_e_ip_literal() {
    let e = env();
    let cfg = Arc::new(e.config());
    let mut c = Client::new(cfg.clone(), "Prueba.Test.").unwrap();
    let out = c.take_output();
    assert!(out.windows(11).any(|w| w == b"prueba.test"));
    let mut c = Client::new(cfg.clone(), "127.0.0.1").unwrap();
    let out = c.take_output();
    let o = crate::hello::Offer::parse(&out[5..]).unwrap();
    assert!(!o.ext_types.contains(&crate::hello::EXT_SERVER_NAME));
    assert!(Client::new(cfg, "con espacio").is_err());
}

#[test]
fn local_esquema_de_firma_atado_a_la_curva() {
    // 0x0403 es ECDSA con P-256: con una hoja P-384 no vale aunque la firma (SHA-256) sea correcta.
    let e = env();
    let mut st = e.setup(Faults { cv_scheme: Some(0x0403), ..Faults::default() });
    let key = sys::ec_generate(Curve::P384).unwrap();
    st.chain = vec![e.ca.issue(&key, &["prueba.test"], NOW - 86_400, NOW + 86_400)];
    st.key = key;
    assert_eq!(failing(e.config(), st).alert_to_send(), Some(Alert::ILLEGAL_PARAMETER));
}

#[test]
fn local_cadena_maxima() {
    let e = env();
    // La hoja y relleno (el verificador de prueba solo mira la hoja): 16 valen, 17 no.
    let mut st = e.setup(Faults::default());
    st.chain.resize(crate::MAX_CHAIN, vec![0x30, 0]);
    let info = round_trip(e.config(), st, b"x");
    assert_eq!(info.peer_chain.len(), crate::MAX_CHAIN);
    let mut st = e.setup(Faults::default());
    st.chain.resize(crate::MAX_CHAIN + 1, vec![0x30, 0]);
    assert_eq!(failing(e.config(), st).alert_to_send(), Some(Alert::BAD_CERTIFICATE));
    // Un Certificate de 128 KiB justos se acepta.
    round_trip(e.config(), e.setup(Faults { certificate_len: Some(crate::MAX_MESSAGE), ..Faults::default() }), b"y");
}

#[test]
fn verificador_de_prueba_con_cadena_vacia() {
    use crate::verify::CertVerifier;
    let e = env();
    assert!(matches!(CaVerifier(e.ca.public()).verify("prueba.test", &[], NOW), Err(CertError::Invalid(_))));
}

/// Conecta y lee hasta un error o el final; devuelve lo leido y el resultado.
fn read_all(cfg: ClientConfig, setup: Setup, send: &[u8]) -> (Vec<u8>, io::Result<()>, bool) {
    let (addr, h) = spawn(setup);
    let mut s = TlsStream::connect(connect(addr), Arc::new(cfg), "prueba.test").unwrap();
    s.write_all(send).unwrap();
    let mut got = Vec::new();
    let mut b = [0u8; 4096];
    let r = loop {
        match s.read(&mut b) {
            Ok(0) => break Ok(()),
            Ok(n) => got.extend_from_slice(&b[..n]),
            Err(e) => break Err(e),
        }
    };
    let unclean = s.closed_without_notify();
    drop(s);
    let _ = h.join();
    (got, r, unclean)
}

#[test]
fn local_registros_vacios() {
    let e = env();
    round_trip(e.config(), e.setup(Faults { empty_records: crate::MAX_EMPTY_RECORDS, ..Faults::default() }), b"x");
    let (_, r, _) = read_all(e.config(), e.setup(Faults { empty_records: crate::MAX_EMPTY_RECORDS + 1, ..Faults::default() }), b"x");
    assert_eq!(r.unwrap_err().kind(), io::ErrorKind::InvalidData);
}

#[test]
fn local_cierre_sin_close_notify() {
    let e = env();
    let reply = b"HTTP/1.1 200 OK\r\n\r\ncuerpo hasta el cierre".to_vec();
    // Entre registros: el final de los datos, como en Chrome y Schannel.
    let mut st = e.setup(Faults { close_after_reply: Some(false), ..Faults::default() });
    st.http_reply = Some(reply.clone());
    let (got, r, unclean) = read_all(e.config(), st, b"GET / HTTP/1.1\r\n\r\n");
    r.unwrap();
    assert_eq!(got, reply);
    assert!(unclean);
    // A mitad de un registro: un corte.
    let mut st = e.setup(Faults { close_after_reply: Some(true), ..Faults::default() });
    st.http_reply = Some(reply.clone());
    let (got, r, _) = read_all(e.config(), st, b"GET / HTTP/1.1\r\n\r\n");
    assert_eq!(got, reply);
    assert_eq!(r.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    // Entre registros pero con un mensaje de handshake a medias (un ticket partido en dos): un corte.
    let (got, r, unclean) = read_all(e.config(), e.setup(Faults { split_ticket_then_close: true, ..Faults::default() }), b"x");
    assert!(got.is_empty());
    assert_eq!(r.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    assert!(!unclean);
}

#[test]
fn local_hibrido_con_cada_suite() {
    let e = env();
    for suite in [CipherSuite::AES_128_GCM_SHA256, CipherSuite::AES_256_GCM_SHA384, CipherSuite::CHACHA20_POLY1305_SHA256] {
        let mut st = e.setup(Faults::default());
        st.suite = suite;
        let info = round_trip(e.config(), st, b"hibrido");
        assert_eq!(info.group, NamedGroup::X25519MLKEM768);
        assert_eq!(info.group.name(), "X25519MLKEM768");
    }
}

#[test]
fn local_hibrido_contra_un_servidor_sin_el_y_tras_un_retry() {
    let e = env();
    // Sin el hibrido: X25519, con la clave que ya iba.
    let info = round_trip(e.config(), e.setup(Faults { groups: Some(&[0x1d, 0x17]), ..Faults::default() }), b"x");
    assert_eq!(info.group, NamedGroup::X25519);
    // El hibrido no va delante: el servidor lo pide con un HelloRetryRequest.
    let mut cfg = e.config();
    cfg.groups = vec![NamedGroup::X25519, NamedGroup::X25519MLKEM768];
    let info = round_trip(cfg, e.setup(Faults { retry_group: Some(0x11ec), ..Faults::default() }), b"y");
    assert_eq!(info.group, NamedGroup::X25519MLKEM768);
    // El servidor solo sabe P-256: HelloRetryRequest desde la oferta por defecto.
    let info = round_trip(e.config(), e.setup(Faults { groups: Some(&[0x17]), ..Faults::default() }), b"z");
    assert_eq!(info.group, NamedGroup::SECP256R1);
}

#[test]
fn local_hibrido_con_respuesta_mal_formada() {
    let e = env();
    let mangles: [fn(&mut Vec<u8>); 7] = [
        |k| k.truncate(1119),
        |k| k.push(0),
        |k| k.truncate(1088),
        |k| *k = k.split_off(1088),
        |k| k.clear(),
        // X25519 todo ceros.
        |k| k[1088..].fill(0),
        |k| k.resize(4096, 0),
    ];
    for (i, m) in mangles.into_iter().enumerate() {
        let err = failing(e.config(), e.setup(Faults { mangle_share: Some(m), ..Faults::default() }));
        assert_eq!(err.alert_to_send(), Some(Alert::ILLEGAL_PARAMETER), "caso {i}: {err:?}");
    }
    // Cifrado o X25519 cambiados sin salirse del formato: otro secreto, y lo delata el primer registro.
    let mangles: [fn(&mut Vec<u8>); 3] = [|k| k[0] ^= 1, |k| k[1087] ^= 0x80, |k| k[1088] ^= 4];
    for (i, m) in mangles.into_iter().enumerate() {
        let err = failing(e.config(), e.setup(Faults { mangle_share: Some(m), ..Faults::default() }));
        assert_eq!(err.alert_to_send(), Some(Alert::BAD_RECORD_MAC), "caso {i}: {err:?}");
    }
    // El hibrido sin haberlo ofrecido.
    let mut cfg = e.config();
    cfg.groups = vec![NamedGroup::X25519, NamedGroup::SECP256R1];
    let err = failing(cfg, e.setup(Faults { share_group: Some(0x11ec), ..Faults::default() }));
    assert_eq!(err.alert_to_send(), Some(Alert::ILLEGAL_PARAMETER), "{err:?}");
    // Un HelloRetryRequest que pide el hibrido cuya clave ya iba.
    let err = failing(e.config(), e.setup(Faults { retry_group: Some(0x11ec), ..Faults::default() }));
    assert_eq!(err.alert_to_send(), Some(Alert::ILLEGAL_PARAMETER), "{err:?}");
}

/// El servidor de prueba hace las comprobaciones de RFC 10024 sobre lo que manda el cliente.
#[test]
fn local_el_servidor_rechaza_un_key_share_hibrido_malo() {
    use std::io::Read as _;
    let e = env();
    let mut good = Client::new(Arc::new(e.config()), "prueba.test").unwrap();
    let hello = good.take_output()[5..].to_vec();
    let offer = crate::hello::Offer::parse(&hello).unwrap();
    let share = offer.shares[0].1.clone();
    let at = hello.windows(share.len()).position(|w| w == share).unwrap();
    // Coeficiente fuera de rango en la clave de encapsulado, X25519 todo ceros y un `key_share` con un
    // byte de menos o de mas.
    let mut bads = Vec::new();
    for (from, len, value) in [(0, 3, 0xff), (1184, 32, 0)] {
        let mut bad = hello.clone();
        bad[at + from..at + from + len].fill(value);
        bads.push(bad);
    }
    for n in [1215, 1217] {
        let mut key = share.clone();
        key.resize(n, 1);
        bads.push(crate::hello::client_hello(&crate::hello::HelloParams {
            random: offer.random,
            session_id: &offer.session_id,
            server_name: Some("prueba.test"),
            alpn: &[],
            suites: &[0x1301],
            groups: &offer.groups,
            shares: &[(0x11ec, key)],
            cookie: None,
            status_request: false,
            scts: false,
        }));
    }
    for bad in bads {
        let (addr, h) = spawn(e.setup(Faults::default()));
        let mut s = connect(addr);
        let mut rec = Vec::new();
        crate::record::plaintext(crate::record::HANDSHAKE, 1, &bad, &mut rec);
        s.write_all(&rec).unwrap();
        let mut alert = [0u8; 7];
        s.read_exact(&mut alert).unwrap();
        assert_eq!(alert, [21, 3, 3, 0, 2, 2, 47]);
        assert!(h.join().unwrap().is_err());
    }
}

/// Corre el guion y cierra con `close_notify`. Devuelve lo que leyo el cliente y, si fallo, la alerta que
/// mando al servidor.
fn script(mut faults: Faults) -> (Vec<u8>, Result<(), Option<Alert>>) {
    let e = env();
    faults.after.push(Step::Record(ALERT, vec![1, 0]));
    let (addr, h) = spawn(e.setup(faults));
    let mut s = match TlsStream::connect(connect(addr), Arc::new(e.config()), "prueba.test") {
        Ok(s) => s,
        Err(err) => {
            let _ = h.join();
            return (Vec::new(), Err(err.alert_to_send()));
        }
    };
    let mut got = Vec::new();
    let mut b = [0u8; 4096];
    let r = loop {
        match s.read(&mut b) {
            Ok(0) => break Ok(()),
            Ok(n) => got.extend_from_slice(&b[..n]),
            Err(err) => break Err(err.get_ref().and_then(|x| x.downcast_ref::<Error>()).and_then(Error::alert_to_send)),
        }
    };
    drop(s);
    let _ = h.join();
    (got, r)
}

fn after(steps: Vec<Step>) -> (Vec<u8>, Result<(), Option<Alert>>) {
    script(Faults { after: steps, ..Faults::default() })
}

fn handshake_record(bytes: &[u8]) -> Step {
    Step::Record(HANDSHAKE, bytes.to_vec())
}

/// Un NewSessionTicket entero.
const TICKET: &[u8] = &[4, 0, 0, 14, 0, 0, 14, 16, 0, 0, 0, 0, 0, 0, 1, 7, 0, 0];

/// RFC 8446, 5 y 5.1: datos de aplicacion vacios antes del Finished o entre los trozos de un mensaje.
#[test]
fn local_datos_vacios_fuera_de_sitio() {
    let empty = || Step::Record(APPLICATION_DATA, Vec::new());
    let (_, r) = script(Faults { before_ee: vec![empty()], ..Faults::default() });
    assert_eq!(r, Err(Some(Alert::UNEXPECTED_MESSAGE)));
    let (head, tail) = (handshake_record(&TICKET[..6]), handshake_record(&TICKET[6..]));
    let (_, r) = after(vec![head.clone(), empty(), tail.clone()]);
    assert_eq!(r, Err(Some(Alert::UNEXPECTED_MESSAGE)));
    // Entre mensajes enteros son relleno valido.
    let (got, r) = after(vec![empty(), head, tail, empty(), Step::Record(APPLICATION_DATA, b"fin".to_vec())]);
    assert_eq!((got, r), (b"fin".to_vec(), Ok(())));
}

/// RFC 9846, 4.7.3: a muchas peticiones de renovar sin datos por medio se contesta una vez, y antes de los
/// siguientes datos, no antes.
#[test]
fn local_key_update_se_contesta_una_vez() {
    let e = env();
    let ask = [handshake_record(&[24, 0, 0, 1, 1]), Step::Rekey];
    let mut steps: Vec<Step> = ask.iter().cloned().cycle().take(2 * 20).collect();
    steps.push(Step::Record(APPLICATION_DATA, b"ya".to_vec()));
    let (addr, h) = spawn(e.setup(Faults { after: steps, report_key_updates: true, ..Faults::default() }));
    let mut s = TlsStream::connect(connect(addr), Arc::new(e.config()), "prueba.test").unwrap();
    let mut b = [0u8; 2];
    s.read_exact(&mut b).unwrap();
    assert_eq!(&b, b"ya");
    // Con los 20 ya leidos no se ha enviado nada.
    assert!(!s.conn.has_output());
    for want in [&b"ku=1;a"[..], b"ku=1;b"] {
        s.write_all(&want[5..]).unwrap();
        let mut b = [0u8; 6];
        s.read_exact(&mut b).unwrap();
        assert_eq!(b, want);
    }
    s.shutdown().unwrap();
    assert!(s.read(&mut b).is_ok_and(|n| n == 0));
    h.join().unwrap().unwrap();
}

/// RFC 9846, 4.7.1: un cliente sin reanudacion ignora los tickets, tambien los que no sabria leer.
#[test]
fn local_tickets_ignorados_sin_leerlos() {
    // Vacio, cortado, con sobras y con mas de siete dias.
    let long = [4, 0, 0, 14, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 1, 7, 0, 0];
    let steps = vec![
        handshake_record(&[4, 0, 0, 0]),
        handshake_record(&[4, 0, 0, 2, 0, 0]),
        handshake_record(&long),
        Step::Record(APPLICATION_DATA, b"sigue".to_vec()),
    ];
    assert_eq!(after(steps), (b"sigue".to_vec(), Ok(())));
}

/// RFC 8446, 4.2: ningun bloque lleva dos extensiones del mismo tipo, tampoco un CertificateRequest.
#[test]
fn local_peticion_de_certificado_con_extension_repetida() {
    let (_, r) = script(Faults { request_cert: true, repeated_request_extension: true, ..Faults::default() });
    assert_eq!(r, Err(Some(Alert::ILLEGAL_PARAMETER)));
}

fn flight(mangle: impl Fn(&mut Vec<Vec<u8>>) + Send + Sync + 'static) -> Result<(), Option<Alert>> {
    script(Faults { mangle_flight: Some(Arc::new(mangle)), ..Faults::default() }).1
}

type Mangle = fn(&mut Vec<Vec<u8>>);

/// Mensajes del vuelo cifrado que faltan, se repiten, se adelantan o van de mas. El vuelo es
/// EncryptedExtensions, Certificate, CertificateVerify y Finished.
#[test]
fn local_vuelo_fuera_de_orden() {
    let unexpected = Err(Some(Alert::UNEXPECTED_MESSAGE));
    let cases: [(&str, Mangle); 9] = [
        ("sin EncryptedExtensions", |f| drop(f.remove(0))),
        ("EncryptedExtensions repetido", |f| f.insert(1, f[0].clone())),
        ("sin Certificate ni CertificateVerify", |f| drop(f.drain(1..3))),
        ("sin Certificate", |f| drop(f.remove(1))),
        ("sin CertificateVerify", |f| drop(f.remove(2))),
        ("Certificate repetido", |f| f.insert(2, f[1].clone())),
        ("CertificateVerify antes que Certificate", |f| f.swap(1, 2)),
        ("CertificateRequest tras Certificate", |f| f.insert(2, vec![13, 0, 0, 11, 0, 0, 8, 0, 13, 0, 4, 0, 2, 4, 3])),
        ("Finished adelantado", |f| f.swap(2, 3)),
    ];
    for (what, mangle) in cases {
        assert_eq!(flight(mangle), unexpected, "{what}");
    }
    // Mensajes que no van nunca en el handshake: ticket, KeyUpdate, ClientHello, ServerHello, vacios.
    for message in [TICKET, &[24, 0, 0, 1, 0], &[1, 0, 0, 0], &[2, 0, 0, 0], &[0, 0, 0, 0], &[254, 0, 0, 0]] {
        let message = message.to_vec();
        assert_eq!(flight(move |f| f.insert(1, message.clone())), unexpected);
    }
    let decode = Err(Some(Alert::DECODE_ERROR));
    // Cadena vacia y mensajes vacios o con sobras.
    assert_eq!(flight(|f| f[1] = vec![11, 0, 0, 4, 0, 0, 0, 0]), decode);
    for i in 0..3 {
        assert_eq!(flight(move |f| f[i] = vec![f[i][0], 0, 0, 0]), decode, "{i}");
    }
    assert_eq!(flight(|f| f[3] = vec![20, 0, 0, 0]), Err(Some(Alert::DECRYPT_ERROR)));
    // Detras del Finished, en su mismo registro, no puede ir nada (cambian las claves).
    assert_eq!(flight(|f| f.push(TICKET.to_vec())), unexpected);
}

/// Los mensajes del handshake partidos en registros de cualquier tamano valen.
#[test]
fn local_vuelo_partido_entre_registros() {
    for size in [1, 3, 5, 64] {
        let (_, r) = script(Faults { flight_record: Some(size), ..Faults::default() });
        assert_eq!(r, Ok(()), "{size}");
    }
}

/// Bytes cambiados en cualquier mensaje del vuelo cifrado (el servidor tiene las claves): nunca se acepta
/// ni hay un panico.
#[test]
fn local_vuelo_con_bytes_al_azar() {
    let e = env();
    for seed in 1..=400u64 {
        let mangle = move |f: &mut Vec<Vec<u8>>| {
            let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let mut next = move || {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as usize
            };
            let m = next() % f.len();
            let message = &mut f[m];
            for _ in 0..1 + next() % 3 {
                // Detras de la cabecera del mensaje, para llegar a su lector.
                let at = if message.len() > 4 { 4 + next() % (message.len() - 4) } else { message.len() };
                match next() % 3 {
                    0 if at < message.len() => message[at] ^= 1 << (next() % 8),
                    1 => message.truncate(at),
                    _ => message.insert(at, next() as u8),
                }
            }
            // La longitud de la cabecera, casi siempre la que toca.
            if next() % 4 != 0 {
                let len = (message.len() - 4) as u32;
                message[1..4].copy_from_slice(&len.to_be_bytes()[1..]);
            }
        };
        let (addr, h) = spawn(e.setup(Faults { mangle_flight: Some(Arc::new(mangle)), ..Faults::default() }));
        let mut c = Client::new(Arc::new(e.config()), "prueba.test").unwrap();
        let mut socket = connect(addr);
        let mut buf = [0u8; 4096];
        // Sin esperar de mas: un mensaje que promete mas de lo que llega se queda esperando.
        socket.set_read_timeout(Some(std::time::Duration::from_millis(100))).unwrap();
        loop {
            socket.write_all(&c.take_output()).unwrap();
            let Ok(n @ 1..) = socket.read(&mut buf) else { break };
            if c.receive(&buf[..n]).is_err() {
                break;
            }
            // Lo unico que un cambio puede dejar igual de valido es el ALPN ausente o lo ignorado; pero el
            // Finished cubre el vuelo entero.
            assert!(c.is_handshaking(), "semilla {seed}");
        }
        drop(socket);
        let _ = h.join();
    }
}

/// Alertas, tipos de registro y mensajes que no tocan despues del handshake.
#[test]
fn local_guion_hostil_tras_el_handshake() {
    let data = || Step::Record(APPLICATION_DATA, b"x".to_vec());
    let alert = |body: &[u8]| Step::Record(ALERT, body.to_vec());
    let (first, rest) = (handshake_record(&TICKET[..6]), handshake_record(&TICKET[6..]));
    let fails = |steps: Vec<Step>, alert: Option<Alert>, what: &str| assert_eq!(after(steps).1, Err(alert), "{what}");
    let unexpected = Some(Alert::UNEXPECTED_MESSAGE);
    let decode = Some(Alert::DECODE_ERROR);
    fails(vec![first.clone(), data(), rest.clone()], unexpected, "datos entre los trozos de un mensaje");
    fails(vec![first.clone(), alert(&[1, 0]), rest.clone()], decode, "alerta entre los trozos de un mensaje");
    fails(vec![alert(&[2])], decode, "alerta partida");
    fails(vec![alert(&[1, 0, 1, 0])], decode, "dos alertas en un registro");
    fails(vec![alert(&[2, 40])], None, "alerta fatal");
    fails(vec![Step::Record(20, vec![1])], unexpected, "change_cipher_spec cifrado");
    fails(vec![Step::Record(24, vec![1])], unexpected, "tipo desconocido");
    fails(vec![Step::Record(0, Vec::new())], unexpected, "relleno sin tipo");
    fails(vec![Step::Raw(vec![21, 3, 3, 0, 2, 1, 0])], unexpected, "alerta sin cifrar");
    fails(vec![Step::Raw(vec![22, 3, 3, 0, 1, 0])], unexpected, "handshake sin cifrar");
    let mut garbage = vec![23, 3, 3, 0, 40];
    garbage.resize(45, 0xa5);
    fails(vec![Step::Raw(garbage)], Some(Alert::BAD_RECORD_MAC), "registro que no autentica");
    let mut huge = vec![23, 3, 3, 0x41, 0x01];
    huge.resize(5 + 0x4101, 0);
    fails(vec![Step::Raw(huge)], Some(Alert::RECORD_OVERFLOW), "registro enorme");
    fails(vec![handshake_record(&[24, 0, 0, 1, 2]), Step::Rekey], Some(Alert::ILLEGAL_PARAMETER), "KeyUpdate con otro valor");
    fails(vec![handshake_record(&[24, 0, 0, 2, 0, 0])], Some(Alert::ILLEGAL_PARAMETER), "KeyUpdate largo");
    let mut trailing = vec![24, 0, 0, 1, 0];
    trailing.extend_from_slice(TICKET);
    fails(vec![handshake_record(&trailing)], unexpected, "mensaje tras un KeyUpdate en su registro");
    fails(vec![handshake_record(&[24, 0, 0, 1, 0]), data()], Some(Alert::BAD_RECORD_MAC), "datos con la clave vieja tras KeyUpdate");
    for message in [&[13, 0, 0, 3, 0, 0, 0][..], &[1, 0, 0, 0], &[2, 0, 0, 0], &[11, 0, 0, 0], &[20, 0, 0, 0]] {
        fails(vec![handshake_record(message)], unexpected, "mensaje que no va tras el handshake");
    }
    fails(vec![handshake_record(&[4, 2, 0, 1])], Some(Alert::ILLEGAL_PARAMETER), "mensaje demasiado largo");
    fails(vec![alert(&[1, 90]); 33], unexpected, "avisos sin parar");
    fails([handshake_record(&[24, 0, 0, 1, 0]), Step::Rekey].into_iter().cycle().take(66).collect(), unexpected, "KeyUpdate sin parar");
    // Lo que si vale: un KeyUpdate partido, y `user_canceled` seguido de `close_notify`.
    let split = vec![handshake_record(&[24, 0]), handshake_record(&[0, 1, 0]), Step::Rekey, data()];
    assert_eq!(after(split), (b"x".to_vec(), Ok(())));
    assert_eq!(after(vec![data(), alert(&[1, 90]), data()]), (b"xx".to_vec(), Ok(())));
    // Tras el `close_notify` no se lee nada mas.
    assert_eq!(after(vec![data(), alert(&[1, 0]), data(), Step::Record(24, vec![1])]), (b"x".to_vec(), Ok(())));
}
