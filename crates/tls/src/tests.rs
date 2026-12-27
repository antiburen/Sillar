//! El cliente contra las trazas completas de RFC 8448: con el ClientHello y las claves efimeras del
//! RFC, cada registro que escribe el cliente tiene que ser identico byte a byte al de la traza, y
//! los del servidor se tienen que aceptar.

use std::sync::Arc;

use crate::client::{Client, ClientConfig, TestHooks};
use crate::error::{Alert, CertError, Error};
use crate::rfc8448::*;
use crate::verify::{CertVerifier, VerifiedChain};
use crate::{CipherSuite, NamedGroup};

pub(crate) fn hex(s: &str) -> Vec<u8> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

/// Acepta exactamente una hoja (la de la traza); cualquier otra cosa es `UntrustedRoot`.
pub(crate) struct Exact(pub Vec<u8>);

impl CertVerifier for Exact {
    fn verify(&self, _: &str, chain: &[Vec<u8>], _: i64) -> Result<VerifiedChain, CertError> {
        if chain.first() == Some(&self.0) { Ok(VerifiedChain { chain: chain.to_vec(), revocation_checked: true }) } else { Err(CertError::UntrustedRoot) }
    }
}

const RFC8448_GROUPS: [NamedGroup; 3] = [NamedGroup::X25519, NamedGroup::SECP256R1, NamedGroup::SECP384R1];

/// Primer certificado de un mensaje Certificate de la traza.
fn leaf_of(cert_msg: &str) -> Vec<u8> {
    let m = hex(cert_msg);
    // Cabecera (4), contexto vacio (1), longitud de la lista (3), longitud del certificado (3).
    let len = ((m[8] as usize) << 16) | ((m[9] as usize) << 8) | m[10] as usize;
    m[11..11 + len].to_vec()
}

fn trace_client(hellos: &[&str], x25519: &str, ec: Option<&str>, cert_msg: &str, compat: bool) -> Client {
    let mut cfg = ClientConfig::new(Arc::new(Exact(leaf_of(cert_msg))));
    // Los de las trazas, sin el hibrido (posterior al RFC).
    cfg.groups = RFC8448_GROUPS.to_vec();
    cfg.compat_mode = compat;
    let hooks = TestHooks {
        hellos: hellos.iter().map(|h| hex(h)).collect(),
        x25519: [hex(x25519).try_into().unwrap()].into_iter().collect(),
        ec: ec.map(hex).into_iter().collect(),
    };
    Client::with_hooks(Arc::new(cfg), "server", hooks).unwrap()
}

#[test]
fn rfc8448_seccion_3_handshake_simple() {
    let mut c = trace_client(S3_CLIENT_HELLOS, S3_CLIENT_X25519, None, S3_CERTIFICATE_MESSAGE, false);
    assert_eq!(c.take_output(), hex(S3_CLIENT_RECORDS[0]));
    c.receive(&hex(S3_SERVER_RECORDS[0])).unwrap();
    assert!(c.take_output().is_empty());
    c.receive(&hex(S3_SERVER_RECORDS[1])).unwrap();
    assert!(!c.is_handshaking());
    assert_eq!(c.take_output(), hex(S3_CLIENT_RECORDS[1]), "Finished del cliente");
    let info = c.info().unwrap();
    assert_eq!(info.cipher_suite, CipherSuite::AES_128_GCM_SHA256);
    assert_eq!(info.group, NamedGroup::X25519);
    assert_eq!(info.signature_scheme, 0x0804);
    assert_eq!(info.alpn, None);
    // NewSessionTicket: se lee y se descarta.
    c.receive(&hex(S3_SERVER_RECORDS[2])).unwrap();
    assert!(c.take_output().is_empty());
    c.write(&hex(S3_CLIENT_APP_DATA)).unwrap();
    assert_eq!(c.take_output(), hex(S3_CLIENT_RECORDS[2]), "datos del cliente");
    c.receive(&hex(S3_SERVER_RECORDS[3])).unwrap();
    let mut buf = [0u8; 100];
    let n = c.read(&mut buf);
    assert_eq!(&buf[..n], &hex(S3_SERVER_APP_DATA)[..]);
    c.close();
    assert_eq!(c.take_output(), hex(S3_CLIENT_RECORDS[3]), "close_notify del cliente");
    c.receive(&hex(S3_SERVER_RECORDS[4])).unwrap();
    assert!(c.peer_closed());
    assert_eq!(c.read(&mut buf), 0);
}

#[test]
fn rfc8448_seccion_3_troceado_byte_a_byte() {
    let mut c = trace_client(S3_CLIENT_HELLOS, S3_CLIENT_X25519, None, S3_CERTIFICATE_MESSAGE, false);
    c.take_output();
    for r in &S3_SERVER_RECORDS[..2] {
        for b in hex(r) {
            c.receive(&[b]).unwrap();
        }
    }
    assert_eq!(c.take_output(), hex(S3_CLIENT_RECORDS[1]));
}

#[test]
fn rfc8448_seccion_5_hello_retry_request() {
    let mut c = trace_client(S5_CLIENT_HELLOS, S5_CLIENT_X25519, Some(S5_CLIENT_P256), S5_CERTIFICATE_MESSAGE, false);
    assert_eq!(c.take_output(), hex(S5_CLIENT_RECORDS[0]));
    c.receive(&hex(S5_SERVER_RECORDS[0])).unwrap();
    assert_eq!(c.take_output(), hex(S5_CLIENT_RECORDS[1]), "segundo ClientHello");
    c.receive(&hex(S5_SERVER_RECORDS[1])).unwrap();
    c.receive(&hex(S5_SERVER_RECORDS[2])).unwrap();
    assert!(!c.is_handshaking());
    assert_eq!(c.take_output(), hex(S5_CLIENT_RECORDS[2]), "Finished del cliente");
    assert_eq!(c.info().unwrap().group, NamedGroup::SECP256R1);
    c.close();
    assert_eq!(c.take_output(), hex(S5_CLIENT_RECORDS[3]));
    c.receive(&hex(S5_SERVER_RECORDS[3])).unwrap();
    assert!(c.peer_closed());
}

#[test]
fn rfc8448_seccion_7_modo_de_compatibilidad() {
    let mut c = trace_client(S7_CLIENT_HELLOS, S7_CLIENT_X25519, None, S7_CERTIFICATE_MESSAGE, true);
    assert_eq!(c.take_output(), hex(S7_CLIENT_RECORDS[0]));
    for r in &S7_SERVER_RECORDS[..3] {
        c.receive(&hex(r)).unwrap();
    }
    assert!(!c.is_handshaking());
    let mut want = hex(S7_CLIENT_RECORDS[1]);
    want.extend_from_slice(&hex(S7_CLIENT_RECORDS[2]));
    assert_eq!(c.take_output(), want, "CCS y Finished del cliente");
    c.close();
    assert_eq!(c.take_output(), hex(S7_CLIENT_RECORDS[3]));
    c.receive(&hex(S7_SERVER_RECORDS[3])).unwrap();
    assert!(c.peer_closed());
}

#[test]
fn rfc8448_el_cambio_de_un_byte_se_rechaza() {
    // Un bit cambiado en cada registro del servidor: alerta y conexion inservible, sin panico.
    let flight = hex(S3_SERVER_RECORDS[1]);
    for i in (0..flight.len()).step_by(7) {
        let mut c = trace_client(S3_CLIENT_HELLOS, S3_CLIENT_X25519, None, S3_CERTIFICATE_MESSAGE, false);
        c.take_output();
        c.receive(&hex(S3_SERVER_RECORDS[0])).unwrap();
        let mut f = flight.clone();
        f[i] ^= 0x10;
        let r = c.receive(&f);
        // Un cambio en la longitud de la cabecera puede dejar el registro a medias, sin error aun.
        if let Err(e) = r {
            assert!(e.alert_to_send().is_some() || matches!(e, Error::PeerAlert(_)), "{i}: {e:?}");
            assert!(!c.take_output().is_empty(), "{i}: sin alerta");
            assert!(c.receive(&[]).is_err());
        } else {
            assert!(c.is_handshaking(), "{i}");
        }
    }
}

#[test]
fn rfc8448_otro_certificado_no_vale() {
    let mut cfg = ClientConfig::new(Arc::new(Exact(vec![1, 2, 3])));
    cfg.groups = RFC8448_GROUPS.to_vec();
    cfg.compat_mode = false;
    let hooks = TestHooks {
        hellos: [hex(S3_CLIENT_HELLOS[0])].into_iter().collect(),
        x25519: [hex(S3_CLIENT_X25519).try_into().unwrap()].into_iter().collect(),
        ec: Default::default(),
    };
    let mut c = Client::with_hooks(Arc::new(cfg), "server", hooks).unwrap();
    c.take_output();
    c.receive(&hex(S3_SERVER_RECORDS[0])).unwrap();
    let e = c.receive(&hex(S3_SERVER_RECORDS[1])).unwrap_err();
    assert!(matches!(e, Error::Certificate(CertError::UntrustedRoot)));
    assert_eq!(e.alert_to_send(), Some(Alert::UNKNOWN_CA));
}

/// Mutaciones deterministas (semilla fija, numero de casos fijo): ningun panico, y o error o espera.
#[test]
fn mutaciones_de_hellos_y_registros() {
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let ch = hex(S5_CLIENT_HELLOS[1]);
    let sh = hex(S3_SERVER_RECORDS[0]);
    for _ in 0..3000 {
        let mut m = if next() % 2 == 0 { ch.clone() } else { sh[5..].to_vec() };
        for _ in 0..1 + next() % 4 {
            let i = (next() as usize) % m.len();
            match next() % 3 {
                0 => m[i] ^= 1 << (next() % 8),
                1 => m.truncate(i),
                _ => m.insert(i, next() as u8),
            }
            if m.is_empty() {
                m.push(2);
            }
        }
        let _ = crate::hello::Offer::parse(&m);
        if m.len() > 4 {
            let _ = crate::hello::ServerHello::parse(&m[4..]).map(|s| s.negotiated());
        }
        let mut c = trace_client(S3_CLIENT_HELLOS, S3_CLIENT_X25519, None, S3_CERTIFICATE_MESSAGE, false);
        c.take_output();
        let mut rec = vec![22, 3, 3, (m.len() >> 8) as u8, m.len() as u8];
        rec.extend_from_slice(&m);
        if c.receive(&rec).is_ok() {
            assert!(c.is_handshaking());
        }
    }
}

/// HTTP/2 mueve el flujo a otro hilo: el cliente y el flujo tienen que ser `Send`.
#[test]
fn cliente_y_flujo_son_send() {
    fn send<T: Send>() {}
    send::<Client>();
    send::<crate::TlsStream<std::net::TcpStream>>();
}

/// Cliente nuevo (con su ClientHello ya enviado) y lo que ofrecio.
fn fresh_client() -> (Client, crate::hello::Offer) {
    let mut c = Client::new(Arc::new(ClientConfig::new(Arc::new(Exact(vec![1])))), "prueba.test").unwrap();
    let out = c.take_output();
    let offer = crate::hello::Offer::parse(&out[5..]).unwrap();
    (c, offer)
}

fn protocol_alert(e: &Error) -> Option<Alert> {
    match e {
        Error::Protocol { alert, .. } => Some(*alert),
        _ => None,
    }
}

#[test]
fn close_notify_en_el_handshake_corta_y_no_se_guarda_mas() {
    // Sin cifrar antes del ServerHello (cualquiera puede inyectarlo): un corte, no un cierre limpio.
    let (mut c, _) = fresh_client();
    assert!(matches!(c.receive(&[21, 3, 3, 0, 2, 1, 0]), Err(Error::UnexpectedEof)));
    assert!(!c.peer_closed());
    assert!(c.receive(&[0; 1000]).is_err());
    assert_eq!(c.buffered(), 0);
    // Tras el close_notify de una conexion establecida, lo que llegue se rechaza sin guardarlo.
    let mut c = trace_client(S3_CLIENT_HELLOS, S3_CLIENT_X25519, None, S3_CERTIFICATE_MESSAGE, false);
    c.take_output();
    for r in &S3_SERVER_RECORDS[..4] {
        c.receive(&hex(r)).unwrap();
    }
    let mut buf = [0u8; 100];
    while c.read(&mut buf) > 0 {}
    c.receive(&hex(S3_SERVER_RECORDS[4])).unwrap();
    assert!(c.peer_closed());
    let e = c.receive(&[23, 3, 3, 0, 20]).unwrap_err();
    assert_eq!(protocol_alert(&e), Some(Alert::UNEXPECTED_MESSAGE));
    assert_eq!(c.buffered(), 0);
}

#[test]
fn ccs_tras_el_handshake_sin_modo_de_compatibilidad() {
    // La traza de la seccion 3 no tiene CCS: uno despues del handshake lo rechaza que ya acabo.
    let mut c = trace_client(S3_CLIENT_HELLOS, S3_CLIENT_X25519, None, S3_CERTIFICATE_MESSAGE, false);
    c.take_output();
    c.receive(&hex(S3_SERVER_RECORDS[0])).unwrap();
    c.receive(&hex(S3_SERVER_RECORDS[1])).unwrap();
    assert!(!c.is_handshaking());
    let e = c.receive(&[20, 3, 3, 0, 1, 1]).unwrap_err();
    assert_eq!(protocol_alert(&e), Some(Alert::UNEXPECTED_MESSAGE));
}

#[test]
fn protocol_version_sin_cifrar_al_primer_hello() {
    let (mut c, _) = fresh_client();
    assert!(matches!(c.receive(&[21, 3, 3, 0, 2, 2, 70]), Err(Error::VersionRefused)));
    // Otra alerta en el mismo momento no permite volver a otra implementacion.
    let (mut c, _) = fresh_client();
    assert!(matches!(c.receive(&[21, 3, 3, 0, 2, 2, 40]), Err(Error::PeerAlert(Alert::HANDSHAKE_FAILURE))));
}

#[test]
fn ccs_mal_formado_y_registro_sin_cifrar_demasiado_largo() {
    let (mut c, _) = fresh_client();
    let e = c.receive(&[20, 3, 3, 0, 1, 2]).unwrap_err();
    assert_eq!(protocol_alert(&e), Some(Alert::UNEXPECTED_MESSAGE));
    // 2^14 + 1 bytes sin cifrar: record_overflow; 2^14 justos se aceptan (y se espera al resto).
    let (mut c, _) = fresh_client();
    let mut rec = vec![22, 3, 3, 0x40, 0x01];
    rec.extend_from_slice(&[2, 0, 0x40, 0]);
    rec.resize(5 + crate::MAX_PLAINTEXT + 1, 0);
    let e = c.receive(&rec).unwrap_err();
    assert_eq!(protocol_alert(&e), Some(Alert::RECORD_OVERFLOW));
    let (mut c, _) = fresh_client();
    rec[4] = 0;
    rec.truncate(5 + crate::MAX_PLAINTEXT);
    c.receive(&rec).unwrap();
    assert!(c.is_handshaking());
}

/// HelloRetryRequest sin cifrar que solo pide repetir con `cookie`.
fn hrr_with_cookie(offer: &crate::hello::Offer, cookie_len: usize) -> Vec<u8> {
    use crate::codec::{put_u16, put_vec};
    let mut b = vec![3, 3];
    b.extend_from_slice(&crate::hello::HRR_RANDOM);
    put_vec(&mut b, 1, |v| v.extend_from_slice(&offer.session_id));
    put_u16(&mut b, CipherSuite::AES_128_GCM_SHA256.0);
    b.push(0);
    put_vec(&mut b, 2, |x| {
        put_u16(x, crate::hello::EXT_SUPPORTED_VERSIONS);
        put_vec(x, 2, |v| put_u16(v, crate::hello::TLS13));
        put_u16(x, crate::hello::EXT_COOKIE);
        put_vec(x, 2, |v| put_vec(v, 2, |c| c.extend(std::iter::repeat_n(0xc0, cookie_len))));
    });
    let mut m = vec![crate::hello::HANDSHAKE_SERVER_HELLO];
    put_vec(&mut m, 3, |x| x.extend_from_slice(&b));
    let mut rec = Vec::new();
    crate::record::plaintext(crate::record::HANDSHAKE, 3, &m, &mut rec);
    rec
}

#[test]
fn cookie_larga_troceada_y_limite() {
    let (mut c, offer) = fresh_client();
    c.receive(&hrr_with_cookie(&offer, crate::MAX_COOKIE)).unwrap();
    // CCS de compatibilidad y el segundo ClientHello en registros de como mucho 2^14.
    let out = c.take_output();
    let mut d = crate::record::Deframer::default();
    d.push(&out);
    let mut hello = Vec::new();
    let mut records = 0;
    while let Some(r) = d.next().unwrap() {
        assert!(r.body.len() <= crate::MAX_PLAINTEXT);
        if r.content_type() == crate::record::HANDSHAKE {
            records += 1;
            hello.extend_from_slice(&r.body);
        }
    }
    assert!(records >= 2, "{records}");
    let second = crate::hello::Offer::parse(&hello).unwrap();
    assert_eq!(second.random, offer.random);
    assert!(second.ext_types.contains(&crate::hello::EXT_COOKIE));
    let (mut c, offer) = fresh_client();
    let e = c.receive(&hrr_with_cookie(&offer, crate::MAX_COOKIE + 1)).unwrap_err();
    assert_eq!(protocol_alert(&e), Some(Alert::ILLEGAL_PARAMETER));
}

/// Lo que se anuncia por defecto: el hibrido primero, con su clave y la de X25519 (distintas).
#[test]
fn oferta_por_defecto_con_el_hibrido() {
    let (_, offer) = fresh_client();
    assert_eq!(offer.groups, [0x11ec, 0x001d, 0x0017, 0x0018]);
    let sizes: Vec<(u16, usize)> = offer.shares.iter().map(|(g, k)| (*g, k.len())).collect();
    assert_eq!(sizes, [(0x11ec, 1216), (0x001d, 32)]);
    assert_ne!(offer.shares[0].1[1184..], offer.shares[1].1[..]);
    // Sin X25519 en la lista, solo la del hibrido; sin el hibrido delante, solo la del primero.
    for (groups, want) in
        [(vec![NamedGroup::X25519MLKEM768, NamedGroup::SECP256R1], vec![0x11ec]), (vec![NamedGroup::X25519, NamedGroup::X25519MLKEM768], vec![0x001d])]
    {
        let mut cfg = ClientConfig::new(Arc::new(Exact(vec![1])));
        cfg.groups = groups;
        let out = Client::new(Arc::new(cfg), "prueba.test").unwrap().take_output();
        let offer = crate::hello::Offer::parse(&out[5..]).unwrap();
        assert_eq!(offer.shares.iter().map(|s| s.0).collect::<Vec<_>>(), want);
    }
}

/// Cuerpo de una funcion del codigo fuente (de la firma a la llave que la cierra).
fn body<'a>(src: &'a str, sig: &str) -> &'a str {
    let start = src.find(sig).unwrap_or_else(|| panic!("{sig}"));
    let end = src[start..].find("\n    }").unwrap() + start;
    &src[start..end]
}

#[test]
fn secreto_compartido_sin_copias() {
    // El secreto X25519 llega por valor: la copia de la pila se borra antes de soltarla.
    let b = body(include_str!("client.rs"), "fn agree(&self, peer: &[u8]) -> Option<Secret>");
    assert!(b.contains("wipe(&mut s)"), "{b}");
}

/// RFC 8446, 5.5: la clave de escritura se renueva antes de pasar de `KEY_UPDATE_AFTER` registros.
#[test]
fn la_clave_de_escritura_se_renueva_sola() {
    let mut c = trace_client(S3_CLIENT_HELLOS, S3_CLIENT_X25519, None, S3_CERTIFICATE_MESSAGE, false);
    c.receive(&hex(S3_SERVER_RECORDS[0])).unwrap();
    c.receive(&hex(S3_SERVER_RECORDS[1])).unwrap();
    c.take_output();
    let records = |out: Vec<u8>| {
        let mut d = crate::record::Deframer::default();
        d.push(&out);
        std::iter::from_fn(move || d.next().unwrap()).count()
    };
    c.set_write_seq(crate::KEY_UPDATE_AFTER - 1);
    c.write(b"a").unwrap();
    assert_eq!(records(c.take_output()), 1);
    // El KeyUpdate con la clave vieja y despues los datos con la nueva.
    c.write(b"b").unwrap();
    assert_eq!(records(c.take_output()), 2);
    c.write(b"c").unwrap();
    assert_eq!(records(c.take_output()), 1);
}

/// Sin reanudacion ni 0-RTT: no se ofrecen `pre_shared_key` ni `early_data`, y un servidor que conteste
/// con una clave precompartida no vale.
#[test]
fn sin_psk_ni_datos_tempranos() {
    use crate::codec::{put_u16, put_vec};
    let (mut c, offer) = fresh_client();
    assert!(!offer.ext_types.contains(&41) && !offer.ext_types.contains(&42), "{:?}", offer.ext_types);
    let mut b = vec![3, 3];
    b.extend_from_slice(&[5; 32]);
    put_vec(&mut b, 1, |v| v.extend_from_slice(&offer.session_id));
    put_u16(&mut b, CipherSuite::AES_128_GCM_SHA256.0);
    b.push(0);
    put_vec(&mut b, 2, |x| {
        put_u16(x, crate::hello::EXT_SUPPORTED_VERSIONS);
        put_vec(x, 2, |v| put_u16(v, crate::hello::TLS13));
        // `pre_shared_key` con la identidad 0.
        put_u16(x, 41);
        put_vec(x, 2, |v| put_u16(v, 0));
    });
    let mut m = vec![crate::hello::HANDSHAKE_SERVER_HELLO];
    put_vec(&mut m, 3, |x| x.extend_from_slice(&b));
    let mut rec = Vec::new();
    crate::record::plaintext(crate::record::HANDSHAKE, 3, &m, &mut rec);
    assert_eq!(protocol_alert(&c.receive(&rec).unwrap_err()), Some(Alert::UNSUPPORTED_EXTENSION));
}

/// Sin azar no hay conexion: falle la peticion que falle, es un error y no sale nada.
#[test]
fn si_el_azar_falla_no_hay_conexion() {
    let config = Arc::new(ClientConfig::new(Arc::new(Exact(vec![1]))));
    let mut failed = 0;
    loop {
        sillar_crypto::prim::test_fail_random(Some(failed));
        let r = Client::new(config.clone(), "prueba.test");
        sillar_crypto::prim::test_fail_random(None);
        match r {
            Ok(_) => break,
            Err(e) => assert!(matches!(e, Error::Crypto), "{e}"),
        }
        failed += 1;
        assert!(failed < 20);
    }
    // Las dos claves (ML-KEM y dos X25519), el `random` y el `session_id`.
    assert_eq!(failed, 5);
}

/// Bytes al azar a un cliente recien creado, sueltos y con forma de registro: un error o esperar, nunca
/// un panico ni darse por conectado.
#[test]
fn bytes_al_azar_antes_de_las_claves() {
    let mut x: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for i in 0..600 {
        let (mut c, _) = fresh_client();
        for _ in 0..1 + next() % 4 {
            let n = (next() % 300) as usize;
            let mut data: Vec<u8> = (0..n).map(|_| next() as u8).collect();
            if i % 3 != 0 {
                // Cabecera de registro creible y, la mitad de las veces, de mensaje de handshake.
                let mut framed = vec![[20, 21, 22, 23][(next() % 4) as usize], 3, 3, 0, 0];
                if i % 3 == 2 {
                    data.splice(0..0, [(next() % 26) as u8, 0, (n >> 8) as u8, n as u8]);
                }
                framed[3..].copy_from_slice(&(data.len() as u16).to_be_bytes());
                framed.extend_from_slice(&data);
                data = framed;
            }
            if c.receive(&data).is_err() {
                assert!(c.is_failed());
                break;
            }
            assert!(c.is_handshaking());
        }
    }
}
