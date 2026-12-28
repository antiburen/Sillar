//! La cadena con certificados y respuestas OCSP fabricados aqui mismo y firmados con las claves
//! propias: por cada regla, un caso que se acepta y el que la incumple.

use std::sync::OnceLock;

use sillar_sys::crypto::{Curve, EcPrivate, RsaPrivate, RsaSignPad};

use super::chain::*;
use super::{Certificate, days_from_civil, display_name};
use crate::der::{self, tlv, wrap};
use crate::prim::sha2::HashKind;
use crate::{Hash, ed25519, fachada, pkix};

mod publicas;

/// 2026-06-01 00:00 UTC.
const NOW: i64 = 1_780_272_000;
const HOST: &str = "www.example.com";

const BC: &[u8] = &[0x55, 0x1d, 0x13];
const KU: &[u8] = &[0x55, 0x1d, 0x0f];
const EKU: &[u8] = &[0x55, 0x1d, 0x25];
const SAN: &[u8] = &[0x55, 0x1d, 0x11];
const NC: &[u8] = &[0x55, 0x1d, 0x1e];
const PC: &[u8] = &[0x55, 0x1d, 0x24];
const AIA: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x01];
const UNKNOWN: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x99, 0x01];

const SERVER: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];
const CLIENT: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x02];
const OCSP_SIGNING: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x09];
const ANY: &[u8] = &[0x55, 0x1d, 0x25, 0x00];

/// Bits de `KeyUsage` como cadena de bits DER.
const DIGITAL: &[u8] = &[7, 0x80];
const ENCIPHER: &[u8] = &[5, 0x20];
const CERT_SIGN: &[u8] = &[2, 0x04];
const BOTH: &[u8] = &[2, 0x84];

enum Key {
    Ec(Curve, Box<EcPrivate>),
    Rsa(Box<RsaPrivate>),
    Ed([u8; 32], [u8; 32]),
}

#[derive(Clone, Copy)]
enum Alg {
    Ecdsa(HashKind),
    Pkcs1(Hash),
    Pss(Hash),
    Ed25519,
}

impl Key {
    fn ec(curve: Curve) -> Key {
        Key::Ec(curve, Box::new(fachada::ec_generate(curve).unwrap()))
    }

    fn rsa(bits: u32) -> Key {
        Key::Rsa(Box::new(fachada::rsa_generate(bits).unwrap()))
    }

    fn ed() -> Key {
        let mut seed = [0u8; 32];
        fachada::random(&mut seed).unwrap();
        Key::Ed(seed, ed25519::public_key(&seed).unwrap())
    }

    fn spki(&self) -> Vec<u8> {
        match self {
            Key::Ec(curve, k) => {
                let oid: &[u8] = match curve {
                    Curve::P256 => pkix::OID_P256,
                    Curve::P384 => pkix::OID_P384,
                    Curve::P521 => &[0x2b, 0x81, 0x04, 0x00, 0x23],
                };
                pkix::spki(pkix::OID_EC, Some((der::OID, oid)), &point(k))
            }
            Key::Rsa(k) => {
                let mut b = Vec::new();
                der::uint(&k.n, &mut b);
                der::uint(&k.e, &mut b);
                pkix::spki(pkix::OID_RSA, Some((der::NULL, &[])), &wrap(der::SEQUENCE, &b))
            }
            Key::Ed(_, public) => pkix::spki(&[0x2b, 0x65, 0x70], None, public),
        }
    }

    /// Los bytes de la clave publica, lo que resume `issuerKeyHash`.
    fn bytes(&self) -> Vec<u8> {
        let spki = self.spki();
        pkix::parse_spki(&spki).unwrap().2.to_vec()
    }

    fn usual_alg(&self) -> Alg {
        match self {
            Key::Ec(Curve::P256, _) => Alg::Ecdsa(HashKind::Sha256),
            Key::Ec(Curve::P384, _) => Alg::Ecdsa(HashKind::Sha384),
            Key::Ec(Curve::P521, _) => Alg::Ecdsa(HashKind::Sha512),
            Key::Rsa(_) => Alg::Pkcs1(Hash::Sha256),
            Key::Ed(..) => Alg::Ed25519,
        }
    }

    fn sign(&self, alg: Alg, data: &[u8]) -> Vec<u8> {
        match (self, alg) {
            (Key::Ec(curve, k), Alg::Ecdsa(h)) => crate::prim::tests::raw_to_der(&fachada::ecdsa_sign(*curve, k, &h.digest(data)).unwrap()),
            (Key::Rsa(k), Alg::Pkcs1(h)) => fachada::rsa_sign(k, h, &fachada::hash(h, &[data]).unwrap(), RsaSignPad::Pkcs1).unwrap(),
            (Key::Rsa(k), Alg::Pss(h)) => {
                let digest = fachada::hash(h, &[data]).unwrap();
                fachada::rsa_sign(k, h, &digest, RsaSignPad::Pss { salt: digest.len() as u32 }).unwrap()
            }
            (Key::Ed(seed, public), Alg::Ed25519) => ed25519::sign(seed, public, data).unwrap().to_vec(),
            _ => panic!("la clave no firma con ese algoritmo"),
        }
    }
}

fn point(k: &EcPrivate) -> Vec<u8> {
    [&[4][..], &k.x, &k.y].concat()
}

/// Claves P-256 compartidas por las pruebas: 0 la raiz, 1 el intermedio, 2 la hoja y mas.
fn key(i: usize) -> &'static Key {
    static KEYS: [OnceLock<Key>; 8] = [const { OnceLock::new() }; 8];
    KEYS[i].get_or_init(|| Key::ec(Curve::P256))
}

/// OID de la firma RSA PKCS #1 v1.5 con `h`.
fn oid_of(h: Hash) -> Vec<u8> {
    let n = match h {
        Hash::Sha1 => 5,
        Hash::Sha256 => 11,
        Hash::Sha384 => 12,
        Hash::Sha512 => 13,
    };
    vec![0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, n]
}

fn algorithm(alg: Alg) -> Vec<u8> {
    let body = match alg {
        Alg::Ecdsa(h) => {
            let n = match h {
                HashKind::Sha256 => 2,
                HashKind::Sha384 => 3,
                HashKind::Sha512 => 4,
            };
            wrap(der::OID, &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, n])
        }
        Alg::Pkcs1(h) => [wrap(der::OID, &oid_of(h)), wrap(der::NULL, &[])].concat(),
        Alg::Pss(h) => {
            let n = match h {
                Hash::Sha384 => 2,
                Hash::Sha512 => 3,
                _ => 1,
            };
            let digest = wrap(der::SEQUENCE, &wrap(der::OID, &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, n]));
            let mgf = [wrap(der::OID, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x08]), digest.clone()].concat();
            let salt = [32, 48, 64][n as usize - 1];
            let params = [wrap(der::CTX0, &digest), wrap(der::CTX1, &wrap(der::SEQUENCE, &mgf)), wrap(0xA2, &wrap(der::INTEGER, &[salt]))].concat();
            [wrap(der::OID, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0a]), wrap(der::SEQUENCE, &params)].concat()
        }
        Alg::Ed25519 => wrap(der::OID, &[0x2b, 0x65, 0x70]),
    };
    wrap(der::SEQUENCE, &body)
}

/// `Name` con los atributos dados (tipo `2.5.4.x`, etiqueta de la cadena, valor).
fn name_of(atvs: &[(u8, u8, &str)]) -> Vec<u8> {
    let mut rdns = Vec::new();
    for &(attr, tag, value) in atvs {
        let atv = [wrap(der::OID, &[0x55, 0x04, attr]), wrap(tag, value.as_bytes())].concat();
        rdns.extend(wrap(0x31, &wrap(der::SEQUENCE, &atv)));
    }
    wrap(der::SEQUENCE, &rdns)
}

fn name(cn: &str) -> Vec<u8> {
    name_of(&[(3, 0x0C, cn)])
}

#[derive(Clone)]
struct Ext {
    oid: &'static [u8],
    critical: bool,
    value: Vec<u8>,
}

#[derive(Clone)]
struct Spec {
    version: u8,
    serial: Vec<u8>,
    issuer: Vec<u8>,
    subject: Vec<u8>,
    not_before: &'static str,
    not_after: &'static str,
    spki: Vec<u8>,
    exts: Vec<Ext>,
}

impl Spec {
    fn without(&mut self, oid: &[u8]) -> &mut Spec {
        self.exts.retain(|e| e.oid != oid);
        self
    }

    fn set(&mut self, oid: &'static [u8], critical: bool, value: Vec<u8>) -> &mut Spec {
        self.without(oid);
        self.exts.push(Ext { oid, critical, value });
        self
    }

    fn der(&self, signer: &Key) -> Vec<u8> {
        self.signed(signer, signer.usual_alg())
    }

    fn signed(&self, signer: &Key, alg: Alg) -> Vec<u8> {
        let mut t = Vec::new();
        if self.version == 3 {
            tlv(der::CTX0, &wrap(der::INTEGER, &[2]), &mut t);
        }
        tlv(der::INTEGER, &self.serial, &mut t);
        t.extend(algorithm(alg));
        t.extend(&self.issuer);
        let time = |s: &str| wrap(if s.len() == 13 { 0x17 } else { 0x18 }, s.as_bytes());
        tlv(der::SEQUENCE, &[time(self.not_before), time(self.not_after)].concat(), &mut t);
        t.extend(&self.subject);
        t.extend(&self.spki);
        if self.version == 3 && !self.exts.is_empty() {
            let mut list = Vec::new();
            for e in &self.exts {
                let mut b = wrap(der::OID, e.oid);
                if e.critical {
                    tlv(0x01, &[0xFF], &mut b);
                }
                tlv(der::OCTET_STRING, &e.value, &mut b);
                list.extend(wrap(der::SEQUENCE, &b));
            }
            tlv(0xA3, &wrap(der::SEQUENCE, &list), &mut t);
        }
        let mut cert = wrap(der::SEQUENCE, &t);
        let signature = signer.sign(alg, &cert);
        cert.extend(algorithm(alg));
        der::bits(&signature, &mut cert);
        wrap(der::SEQUENCE, &cert)
    }
}

fn basic(ca: bool, path: Option<u8>) -> Vec<u8> {
    let mut b = Vec::new();
    if ca {
        tlv(0x01, &[0xFF], &mut b);
    }
    if let Some(p) = path {
        tlv(der::INTEGER, &[p], &mut b);
    }
    wrap(der::SEQUENCE, &b)
}

fn usage(bits: &[u8]) -> Vec<u8> {
    wrap(der::BIT_STRING, bits)
}

fn purposes(oids: &[&[u8]]) -> Vec<u8> {
    wrap(der::SEQUENCE, &oids.iter().flat_map(|o| wrap(der::OID, o)).collect::<Vec<_>>())
}

/// `subjectAltName`: (etiqueta de `GeneralName`, contenido).
fn alt(names: &[(u8, &[u8])]) -> Vec<u8> {
    wrap(der::SEQUENCE, &names.iter().flat_map(|(t, v)| wrap(*t, v)).collect::<Vec<_>>())
}

fn dns(names: &[&str]) -> Vec<u8> {
    alt(&names.iter().map(|n| (0x82, n.as_bytes())).collect::<Vec<_>>())
}

/// `nameConstraints`: subarboles permitidos y excluidos como (etiqueta, contenido).
fn constraints(permitted: &[(u8, &[u8])], excluded: &[(u8, &[u8])]) -> Vec<u8> {
    let trees = |l: &[(u8, &[u8])]| l.iter().flat_map(|(t, v)| wrap(der::SEQUENCE, &wrap(*t, v))).collect::<Vec<u8>>();
    let mut b = Vec::new();
    if !permitted.is_empty() {
        tlv(der::CTX0, &trees(permitted), &mut b);
    }
    if !excluded.is_empty() {
        tlv(der::CTX1, &trees(excluded), &mut b);
    }
    wrap(der::SEQUENCE, &b)
}

fn spec(subject: &str, issuer: &str, subject_key: &Key) -> Spec {
    Spec {
        version: 3,
        serial: vec![5],
        issuer: name(issuer),
        subject: name(subject),
        not_before: "260101000000Z",
        not_after: "270101000000Z",
        spki: subject_key.spki(),
        exts: Vec::new(),
    }
}

fn ca(subject: &str, issuer: &str, subject_key: &Key) -> Spec {
    let mut s = spec(subject, issuer, subject_key);
    s.set(BC, true, basic(true, None)).set(KU, true, usage(CERT_SIGN));
    s
}

fn end(issuer: &str, subject_key: &Key) -> Spec {
    let mut s = spec(HOST, issuer, subject_key);
    s.set(SAN, false, dns(&[HOST])).set(EKU, false, purposes(&[SERVER])).set(KU, true, usage(DIGITAL));
    s
}

/// Descarta lo que devuelven los cambios encadenados.
fn done(_: &mut Spec) {}

/// La cadena de siempre: raiz (clave 0), intermedio (1) y hoja (2).
#[derive(Clone)]
struct World {
    root: Spec,
    inter: Spec,
    leaf: Spec,
}

fn world() -> World {
    World { root: ca("Root", "Root", key(0)), inter: ca("Inter", "Root", key(1)), leaf: end("Inter", key(2)) }
}

fn anchors(list: &[Vec<u8>]) -> TrustAnchors {
    let mut a = TrustAnchors::new();
    for c in list {
        assert!(a.add(c.clone()));
    }
    a
}

fn verify(anchor: &[Vec<u8>], sent: &[Vec<u8>], host: &str) -> Result<Verified, ChainError> {
    verify_server(&anchors(anchor), sent, Request { server_name: host, now: NOW, ocsp: None, scts: None })
}

impl World {
    fn certs(&self) -> [Vec<u8>; 3] {
        [self.root.der(key(0)), self.inter.der(key(0)), self.leaf.der(key(1))]
    }

    fn run(&self, host: &str) -> Result<Verified, ChainError> {
        let [root, inter, leaf] = self.certs();
        verify(&[root], &[leaf, inter], host)
    }
}

/// El resultado de la cadena de siempre con un cambio.
fn with(change: impl FnOnce(&mut World)) -> Result<(), ChainError> {
    let mut w = world();
    change(&mut w);
    w.run(HOST).map(|_| ())
}

#[test]
fn la_cadena_buena() {
    let w = world();
    let [root, inter, leaf] = w.certs();
    let v = verify(std::slice::from_ref(&root), &[leaf.clone(), inter.clone()], HOST).unwrap();
    assert_eq!(v.chain, vec![leaf, inter, root]);
    assert!(!v.revocation_checked);
}

#[test]
fn cada_algoritmo_de_firma() {
    let signers = [
        (Key::ec(Curve::P256), vec![Alg::Ecdsa(HashKind::Sha256), Alg::Ecdsa(HashKind::Sha384), Alg::Ecdsa(HashKind::Sha512)]),
        (Key::ec(Curve::P384), vec![Alg::Ecdsa(HashKind::Sha384), Alg::Ecdsa(HashKind::Sha256)]),
        (Key::ec(Curve::P521), vec![Alg::Ecdsa(HashKind::Sha512), Alg::Ecdsa(HashKind::Sha256)]),
        (
            Key::rsa(2048),
            vec![
                Alg::Pkcs1(Hash::Sha256),
                Alg::Pkcs1(Hash::Sha384),
                Alg::Pkcs1(Hash::Sha512),
                Alg::Pss(Hash::Sha256),
                Alg::Pss(Hash::Sha384),
                Alg::Pss(Hash::Sha512),
            ],
        ),
        (Key::ed(), vec![Alg::Ed25519]),
    ];
    for (i, (signer, algs)) in signers.iter().enumerate() {
        let root = ca("Root", "Root", signer).der(signer);
        for (j, &alg) in algs.iter().enumerate() {
            let leaf = end("Root", key(2)).signed(signer, alg);
            assert!(verify(std::slice::from_ref(&root), std::slice::from_ref(&leaf), HOST).is_ok(), "clave {i}, algoritmo {j}");
            // La firma que no se puede ni leer.
            let mut junk = leaf.clone();
            let at = junk.len() - Certificate::parse(&leaf).unwrap().signature.len();
            junk[at] ^= 1;
            assert_eq!(verify(std::slice::from_ref(&root), &[junk], HOST), Err(ChainError::UnknownAuthority), "clave {i}, algoritmo {j}");
            // Un bit de la firma: ningun camino.
            let mut bad = leaf;
            *bad.last_mut().unwrap() ^= 1;
            assert_eq!(verify(std::slice::from_ref(&root), &[bad], HOST), Err(ChainError::UnknownAuthority), "clave {i}, algoritmo {j}");
        }
    }
}

#[test]
fn firma_de_otra_clave_o_de_otro_tipo() {
    let signers = [Key::ec(Curve::P256), Key::ec(Curve::P521), Key::rsa(2048), Key::ed()];
    for (i, signer) in signers.iter().enumerate() {
        let root = ca("Root", "Root", signer).der(signer);
        for (j, other) in signers.iter().enumerate().filter(|&(j, _)| j != i) {
            let leaf = end("Root", key(2)).der(other);
            assert_eq!(verify(std::slice::from_ref(&root), &[leaf], HOST), Err(ChainError::UnknownAuthority), "clave {i}, firma {j}");
        }
    }
}

#[test]
fn sha1_no_se_admite() {
    let signer = Key::rsa(2048);
    let root = ca("Root", "Root", &signer).der(&signer);
    let leaf = end("Root", key(2)).signed(&signer, Alg::Pkcs1(Hash::Sha1));
    assert_eq!(verify(std::slice::from_ref(&root), &[leaf], HOST), Err(ChainError::WeakSignature));
    // La firma propia del ancla no se mira: una raiz antigua autofirmada con SHA-1 sirve.
    let old = ca("Root", "Root", &signer).signed(&signer, Alg::Pkcs1(Hash::Sha1));
    let leaf = end("Root", key(2)).der(&signer);
    assert!(verify(&[old], &[leaf], HOST).is_ok());
    // MD5 (1.2.840.113549.1.1.4): el algoritmo no se conoce.
    assert!(signature_alg_of(&[wrap(der::OID, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x04]), wrap(der::NULL, &[])].concat()).is_none());
}

#[test]
fn claves_cortas_o_de_tipo_desconocido() {
    let short = Key::rsa(1024);
    // Raiz corta: ni como emisora ni como hoja.
    let root = ca("Root", "Root", &short).der(&short);
    let leaf = end("Root", key(2)).der(&short);
    assert_eq!(verify(&[root], &[leaf], HOST), Err(ChainError::WeakKey));
    // Intermedio y hoja cortos.
    let root = ca("Root", "Root", key(0)).der(key(0));
    let inter = ca("Inter", "Root", &short).der(key(0));
    let leaf = end("Inter", key(2)).der(&short);
    assert_eq!(verify(std::slice::from_ref(&root), &[leaf, inter], HOST), Err(ChainError::WeakKey));
    let leaf = end("Root", &short).der(key(0));
    assert_eq!(verify(std::slice::from_ref(&root), &[leaf], HOST), Err(ChainError::WeakKey));
    // Hoja con una clave de un tipo que no se admite (DSA, 1.2.840.10040.4.1).
    let mut w = world();
    w.leaf.spki = pkix::spki(&[0x2a, 0x86, 0x48, 0xce, 0x38, 0x04, 0x01], None, &[2, 1, 1]);
    assert_eq!(w.run(HOST), Err(ChainError::WeakKey));
}

#[test]
fn fechas_de_cada_eslabon() {
    let old = |s: &mut Spec| s.not_after = "260531235959Z";
    let future = |s: &mut Spec| s.not_before = "260601000001Z";
    for pick in [|w: &mut World| &mut w.root, |w: &mut World| &mut w.inter, |w: &mut World| &mut w.leaf] as [fn(&mut World) -> &mut Spec; 3] {
        assert_eq!(with(|w| old(pick(w))), Err(ChainError::Expired));
        assert_eq!(with(|w| future(pick(w))), Err(ChainError::NotYetValid));
        // Los dos extremos entran.
        assert_eq!(with(|w| pick(w).not_after = "260601000000Z"), Ok(()));
        assert_eq!(with(|w| pick(w).not_before = "260601000000Z"), Ok(()));
    }
    assert_eq!(NOW, days_from_civil(2026, 6, 1) * 86400);
}

#[test]
fn restricciones_basicas() {
    assert_eq!(with(|w| done(w.inter.without(BC))), Err(ChainError::BasicConstraints));
    assert_eq!(with(|w| done(w.inter.set(BC, true, basic(false, None)))), Err(ChainError::BasicConstraints));
    assert_eq!(with(|w| done(w.root.without(BC))), Err(ChainError::BasicConstraints));
    assert_eq!(with(|w| w.root.version = 1), Err(ChainError::BasicConstraints));
    assert_eq!(with(|w| w.inter.version = 1), Err(ChainError::BasicConstraints));
    // Una hoja que es CA.
    assert_eq!(with(|w| done(w.leaf.set(BC, true, basic(true, None)))), Err(ChainError::BasicConstraints));
    assert_eq!(with(|w| done(w.leaf.set(BC, true, basic(false, None)))), Ok(()));
}

#[test]
fn longitud_del_camino() {
    assert_eq!(with(|w| done(w.inter.set(BC, true, basic(true, Some(0))))), Ok(()));
    assert_eq!(with(|w| done(w.root.set(BC, true, basic(true, Some(1))))), Ok(()));
    assert_eq!(with(|w| done(w.root.set(BC, true, basic(true, Some(0))))), Err(ChainError::BasicConstraints));
    // Un intermedio emitido a si mismo (cambio de clave) no cuenta.
    let mut w = world();
    w.root.set(BC, true, basic(true, Some(1)));
    let [root, inter, _] = w.certs();
    let rollover = ca("Inter", "Inter", key(3)).der(key(1));
    let leaf = end("Inter", key(2)).der(key(3));
    assert!(verify(std::slice::from_ref(&root), &[leaf.clone(), rollover.clone(), inter], HOST).is_ok());
    // Y con otro nombre, si.
    let other = ca("Other", "Inter", key(3)).der(key(1));
    let leaf2 = end("Other", key(2)).der(key(3));
    let inter = w.inter.der(key(0));
    assert_eq!(verify(&[root], &[leaf2, other, inter], HOST), Err(ChainError::BasicConstraints));
}

#[test]
fn uso_de_la_clave() {
    assert_eq!(with(|w| done(w.inter.set(KU, true, usage(DIGITAL)))), Err(ChainError::KeyUsage));
    assert_eq!(with(|w| done(w.root.set(KU, true, usage(DIGITAL)))), Err(ChainError::KeyUsage));
    assert_eq!(with(|w| done(w.inter.without(KU))), Ok(()));
    assert_eq!(with(|w| done(w.leaf.set(KU, true, usage(ENCIPHER)))), Err(ChainError::KeyUsage));
    assert_eq!(with(|w| done(w.leaf.set(KU, true, usage(BOTH)))), Err(ChainError::KeyUsage));
    assert_eq!(with(|w| done(w.leaf.without(KU))), Ok(()));
}

#[test]
fn uso_extendido() {
    assert_eq!(with(|w| done(w.leaf.set(EKU, false, purposes(&[CLIENT])))), Err(ChainError::ExtendedKeyUsage));
    assert_eq!(with(|w| done(w.leaf.set(EKU, false, purposes(&[ANY])))), Err(ChainError::ExtendedKeyUsage));
    assert_eq!(with(|w| done(w.leaf.without(EKU))), Ok(()));
    for pick in [|w: &mut World| &mut w.root, |w: &mut World| &mut w.inter] as [fn(&mut World) -> &mut Spec; 2] {
        assert_eq!(with(|w| done(pick(w).set(EKU, false, purposes(&[CLIENT])))), Err(ChainError::ExtendedKeyUsage));
        assert_eq!(with(|w| done(pick(w).set(EKU, false, purposes(&[CLIENT, SERVER])))), Ok(()));
        assert_eq!(with(|w| done(pick(w).set(EKU, false, purposes(&[ANY])))), Ok(()));
    }
}

#[test]
fn nombres_solo_en_subject_alt_name() {
    let w = world();
    assert_eq!(w.run("other.example.com"), Err(ChainError::NameMismatch));
    // El CN lleva el nombre, pero no hay SAN.
    assert_eq!(with(|w| done(w.leaf.without(SAN))), Err(ChainError::NameMismatch));
    // Sujeto vacio: el SAN tiene que ser critico.
    let empty = wrap(der::SEQUENCE, &[]);
    assert_eq!(with(|w| w.leaf.subject = empty.clone()), Err(ChainError::Invalid));
    assert_eq!(
        with(|w| {
            w.leaf.subject = empty.clone();
            w.leaf.set(SAN, true, dns(&[HOST]));
        }),
        Ok(())
    );
    // Una IP literal solo casa con iPAddress.
    let mut w = world();
    w.leaf.set(SAN, false, alt(&[(0x87, &[10, 0, 0, 1])]));
    assert!(w.run("10.0.0.1").is_ok());
    w.leaf.set(SAN, false, dns(&["10.0.0.1"]));
    assert_eq!(w.run("10.0.0.1"), Err(ChainError::NameMismatch));
}

#[test]
fn campos_que_exige_la_norma() {
    let empty = wrap(der::SEQUENCE, &[]);
    for serial in [vec![0], vec![0x80], vec![0x01; 21]] {
        assert_eq!(with(|w| w.leaf.serial = serial.clone()), Err(ChainError::Invalid), "{serial:?}");
        assert_eq!(with(|w| w.inter.serial = serial.clone()), Err(ChainError::Invalid), "{serial:?}");
    }
    // Las raices antiguas con numero cero siguen valiendo.
    assert_eq!(with(|w| w.root.serial = vec![0]), Ok(()));
    assert_eq!(with(|w| w.leaf.serial = [&[0][..], &[0xFF; 19]].concat()), Ok(()));
    // Emisor o sujeto vacios en una CA.
    let mut w = world();
    w.inter.subject = empty.clone();
    w.leaf.issuer = empty.clone();
    assert_eq!(w.run(HOST), Err(ChainError::Invalid));
    let mut w = world();
    w.root.subject = empty.clone();
    w.root.issuer = empty.clone();
    w.inter.issuer = empty.clone();
    assert_eq!(w.run(HOST), Err(ChainError::Invalid));
    // Restricciones de nombre en la hoja.
    assert_eq!(with(|w| done(w.leaf.set(NC, false, constraints(&[(0x82, b"example.com")], &[])))), Err(ChainError::Invalid));
}

#[test]
fn authority_info_access() {
    let access = |inner: Vec<u8>| wrap(der::SEQUENCE, &wrap(der::SEQUENCE, &inner));
    let good = [wrap(der::OID, &[0x2b, 0x06, 0x01]), wrap(0x86, b"http://ca.test/")].concat();
    assert_eq!(with(|w| done(w.leaf.set(AIA, false, access(good.clone())))), Ok(()));
    let bad = [
        wrap(der::SEQUENCE, &[]),
        access(wrap(der::OID, &[0x2b, 0x06, 0x01])),
        access(wrap(0x86, b"x")),
        access([good.clone(), wrap(0x86, b"x")].concat()),
        access([wrap(der::OCTET_STRING, b"x"), wrap(0x86, b"x")].concat()),
        access([wrap(der::OID, &[0x2b]), wrap(der::OCTET_STRING, b"x")].concat()),
        wrap(der::OCTET_STRING, b"x"),
    ];
    for value in bad {
        assert_eq!(with(|w| done(w.leaf.set(AIA, false, value.clone()))), Err(ChainError::Invalid), "{value:?}");
        assert_eq!(with(|w| done(w.inter.set(AIA, false, value.clone()))), Err(ChainError::Invalid), "{value:?}");
    }
}

#[test]
fn extensiones_criticas_y_de_politicas() {
    let null = wrap(der::NULL, &[]);
    for pick in [|w: &mut World| &mut w.root, |w: &mut World| &mut w.inter, |w: &mut World| &mut w.leaf] as [fn(&mut World) -> &mut Spec; 3] {
        assert_eq!(with(|w| done(pick(w).set(UNKNOWN, false, null.clone()))), Ok(()));
        assert_eq!(with(|w| done(pick(w).set(UNKNOWN, true, null.clone()))), Err(ChainError::CriticalExtension));
        // No se procesan politicas: quien las exige no entra, sea o no critica.
        let require = wrap(der::SEQUENCE, &wrap(0x80, &[0]));
        for critical in [false, true] {
            assert_eq!(with(|w| done(pick(w).set(PC, critical, require.clone()))), Err(ChainError::CriticalExtension));
        }
    }
}

#[test]
fn restricciones_de_nombre_dns() {
    let run = |permitted: &[&str], excluded: &[&str], names: &[&str], host: &str| {
        let list = |l: &[&str]| l.iter().map(|n| (0x82u8, n.as_bytes().to_vec())).collect::<Vec<_>>();
        let (p, e) = (list(permitted), list(excluded));
        let p: Vec<(u8, &[u8])> = p.iter().map(|(t, v)| (*t, &v[..])).collect();
        let e: Vec<(u8, &[u8])> = e.iter().map(|(t, v)| (*t, &v[..])).collect();
        let mut w = world();
        w.inter.set(NC, true, constraints(&p, &e));
        w.leaf.set(SAN, false, dns(names));
        w.run(host).map(|_| ())
    };
    let no = Err(ChainError::NameConstraints);
    assert_eq!(run(&["example.com"], &[], &[HOST], HOST), Ok(()));
    assert_eq!(run(&["EXAMPLE.com"], &[], &["www.example.COM"], HOST), Ok(()));
    assert_eq!(run(&[HOST], &[], &[HOST], HOST), Ok(()));
    assert_eq!(run(&[""], &[], &[HOST], HOST), Ok(()));
    assert_eq!(run(&["ample.com"], &[], &[HOST], HOST), no);
    assert_eq!(run(&["other.test"], &[], &[HOST], HOST), no);
    assert_eq!(run(&["other.test", "example.com"], &[], &[HOST], HOST), Ok(()));
    // Todos los nombres del certificado, no solo el usado.
    assert_eq!(run(&["example.com"], &[], &[HOST, "evil.test"], HOST), no);
    assert_eq!(run(&[], &["evil.test"], &[HOST, "evil.test"], HOST), no);
    assert_eq!(run(&[], &["example.com"], &[HOST], HOST), no);
    assert_eq!(run(&[], &["example.com."], &[HOST], HOST), no);
    assert_eq!(run(&[], &[""], &[HOST], HOST), no);
    assert_eq!(run(&[], &[HOST], &["www.example.com."], HOST), no);
    assert_eq!(run(&[], &["other.test"], &[HOST], HOST), Ok(()));
    // Excluido gana a permitido.
    assert_eq!(run(&["example.com"], &[HOST], &[HOST], HOST), no);
    // Comodines: permitido si todo lo que cubre lo esta; excluido si algo lo esta.
    assert_eq!(run(&["example.com"], &[], &["*.example.com"], HOST), Ok(()));
    assert_eq!(run(&[HOST], &[], &["*.example.com"], HOST), no);
    assert_eq!(run(&[], &[HOST], &["*.example.com"], "a.example.com"), no);
    assert_eq!(run(&[], &["EXAMPLE.com"], &["*.example.com"], HOST), no);
    assert_eq!(run(&[], &["a.b.example.com"], &["*.example.com"], HOST), Ok(()));
    assert_eq!(run(&[], &["other.test"], &["*.example.com"], HOST), Ok(()));
    // Con punto final no es un `dNSName`.
    assert_eq!(run(&["example.com"], &[], &[HOST, "www.example.com."], HOST), no);
    // Un nombre que no es DNS bajo una restriccion DNS.
    for bad in ["www..example.com", "w w.example.com", "w*.example.com", "a.*.example.com"] {
        assert_eq!(run(&["example.com"], &[], &[HOST, bad], HOST), no, "{bad}");
    }
    // Restricciones mal formadas.
    for bad in [".example.com", "*.example.com", "exa mple.com", "example..com", "example.com."] {
        assert_eq!(run(&[bad], &[], &[HOST], HOST), no, "{bad}");
    }
}

#[test]
fn restricciones_de_nombre_ip() {
    let run = |permitted: &[&[u8]], excluded: &[&[u8]], ips: &[&[u8]]| {
        let list = |l: &[&[u8]]| l.iter().map(|v| (0x87u8, v.to_vec())).collect::<Vec<_>>();
        let (p, e) = (list(permitted), list(excluded));
        let p: Vec<(u8, &[u8])> = p.iter().map(|(t, v)| (*t, &v[..])).collect();
        let e: Vec<(u8, &[u8])> = e.iter().map(|(t, v)| (*t, &v[..])).collect();
        let mut w = world();
        w.inter.set(NC, true, constraints(&p, &e));
        w.leaf.set(SAN, false, alt(&ips.iter().map(|i| (0x87, *i)).collect::<Vec<_>>()));
        w.run("10.1.2.3").map(|_| ())
    };
    let no = Err(ChainError::NameConstraints);
    let net: &[u8] = &[10, 1, 0, 0, 255, 255, 0, 0];
    let ip: &[u8] = &[10, 1, 2, 3];
    let out: &[u8] = &[10, 2, 0, 1];
    let mut v6 = [0u8; 16];
    v6[0] = 0xfd;
    let v6net: Vec<u8> = [&v6[..], &[0xff; 8], &[0; 8]].concat();
    assert_eq!(run(&[net], &[], &[ip]), Ok(()));
    assert_eq!(run(&[net], &[], &[ip, out]), no);
    assert_eq!(run(&[], &[net], &[ip]), no);
    assert_eq!(run(&[], &[&[10, 2, 0, 0, 255, 255, 0, 0]], &[ip]), Ok(()));
    // Las familias no se mezclan: con solo IPv4 permitido, una IPv6 no entra.
    assert_eq!(run(&[net], &[], &[ip, &v6]), no);
    assert_eq!(run(&[net, &v6net], &[], &[ip, &v6]), Ok(()));
    assert_eq!(run(&[], &[&v6net], &[ip, &v6]), no);
    // Ni una IPv4 entra por un permitido IPv6.
    assert_eq!(run(&[&v6net], &[], &[ip]), no);
    // Longitud o mascara que no son validas.
    for bad in [&[10, 1, 0, 0][..], &[10, 1, 0, 0, 255, 0, 255, 0], &[10, 1, 0, 0, 255, 0xA0, 0, 0], &[10, 1, 0, 0, 255, 255, 0, 0, 0]] {
        assert_eq!(run(&[], &[bad], &[ip]), no, "{bad:?}");
    }
}

#[test]
fn restricciones_de_nombre_de_directorio_y_otras_formas() {
    let org = |tag, v| name_of(&[(10, tag, v)]);
    let run = |permitted: Option<Vec<u8>>, excluded: Option<Vec<u8>>, subject: Vec<u8>| {
        let p: Vec<(u8, &[u8])> = permitted.iter().map(|v| (0xA4, &v[..])).collect();
        let e: Vec<(u8, &[u8])> = excluded.iter().map(|v| (0xA4, &v[..])).collect();
        let mut w = world();
        w.inter.set(NC, true, constraints(&p, &e));
        w.leaf.subject = subject;
        w.run(HOST).map(|_| ())
    };
    let no = Err(ChainError::NameConstraints);
    let acme = org(0x0C, "Acme Corp");
    let inside = name_of(&[(10, 0x0C, "Acme Corp"), (3, 0x0C, HOST)]);
    assert_eq!(run(Some(acme.clone()), None, inside.clone()), Ok(()));
    // Otra codificacion, mayusculas o espacios: sigue siendo el mismo.
    assert_eq!(run(Some(acme.clone()), None, org(0x13, "ACME  corp")), Ok(()));
    assert_eq!(run(Some(acme.clone()), None, org(0x0C, "Other")), no);
    assert_eq!(run(Some(acme.clone()), None, name(HOST)), no);
    assert_eq!(run(None, Some(acme.clone()), inside), no);
    assert_eq!(run(None, Some(acme.clone()), org(0x13, "acme corp")), no);
    assert_eq!(run(None, Some(acme.clone()), org(0x0C, "Other")), Ok(()));
    // Lo que no se sabe comparar no esta permitido y si excluido.
    assert_eq!(run(Some(acme.clone()), None, org(0x0C, "Acme C\u{f3}rp")), no);
    assert_eq!(run(None, Some(acme.clone()), org(0x0C, "\u{100}cme Corp")), no);
    assert_eq!(run(None, Some(acme.clone()), org(0x1E, "xx")), no);
    // Un sujeto con mas atributos de los que se cruzan.
    let many = |n: usize| name_of(&std::iter::once((10, 0x0C, "Acme Corp")).chain((1..n).map(|_| (11, 0x0C, "x"))).collect::<Vec<_>>());
    assert_eq!(run(Some(acme.clone()), None, many(64)), Ok(()));
    assert_eq!(run(Some(acme.clone()), None, many(65)), no);
    // Sujeto vacio: no hay nombre de directorio que comprobar.
    let mut w = world();
    let p = [(0xA4u8, &acme[..])];
    w.inter.set(NC, true, constraints(&p, &[]));
    w.leaf.subject = wrap(der::SEQUENCE, &[]);
    w.leaf.set(SAN, true, dns(&[HOST]));
    assert!(w.run(HOST).is_ok());

    // Formas que no se procesan: solo estorban si el certificado tiene un nombre de esa forma.
    for (tag, value) in [(0x81u8, &b"a@example.com"[..]), (0x86, b"http://x.test/"), (0xA0, &[0x06, 0x01, 0x2a, 0xa0, 0x02, 0x05, 0x00])] {
        for permitted in [false, true] {
            let tree = [(tag, value)];
            let (p, e) = if permitted { (&tree[..], &[][..]) } else { (&[][..], &tree[..]) };
            let mut w = world();
            w.inter.set(NC, true, constraints(p, e));
            assert!(w.run(HOST).is_ok(), "{tag:x}");
            w.leaf.set(SAN, false, alt(&[(0x82, HOST.as_bytes()), (tag, value)]));
            assert_eq!(w.run(HOST), Err(ChainError::NameConstraints), "{tag:x}");
        }
    }
    // El correo dentro del sujeto es un nombre rfc822.
    let email = [wrap(der::OID, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x01]), wrap(0x16, b"a@example.com")].concat();
    let mut w = world();
    let tree = [(0x81u8, &b"example.com"[..])];
    w.inter.set(NC, true, constraints(&tree, &[]));
    w.leaf.subject = wrap(der::SEQUENCE, &wrap(0x31, &wrap(der::SEQUENCE, &email)));
    assert_eq!(w.run(HOST), Err(ChainError::NameConstraints));
}

#[test]
fn restricciones_de_nombre_quien_las_pone_y_a_quien() {
    let only = |name: &str| constraints(&[(0x82, name.as_bytes())], &[]);
    let no = Err(ChainError::NameConstraints);
    // Las del ancla tambien.
    assert_eq!(with(|w| done(w.root.set(NC, true, only("other.test")))), no);
    assert_eq!(with(|w| done(w.root.set(NC, false, only("example.com")))), Ok(()));
    // Las propias no se aplican al nombre de quien las lleva; las de arriba, si.
    assert_eq!(with(|w| done(w.inter.set(SAN, false, dns(&["other.test"])).set(NC, true, only("example.com")))), Ok(()));
    assert_eq!(
        with(|w| {
            w.root.set(NC, true, only("example.com"));
            w.inter.set(SAN, false, dns(&["other.test"]));
        }),
        no
    );
    // La hoja no queda fuera aunque su emisor se llame como ella.
    let mut w = world();
    w.inter = ca(HOST, "Root", key(1));
    w.inter.set(NC, true, only("other.test"));
    w.leaf = end(HOST, key(2));
    assert_eq!(w.run(HOST).map(|_| ()), no);
    // Vacias, o con una lista vacia.
    for bad in [wrap(der::SEQUENCE, &[]), wrap(der::SEQUENCE, &wrap(der::CTX0, &[])), wrap(der::SEQUENCE, &wrap(der::CTX1, &[]))] {
        assert_eq!(with(|w| done(w.inter.set(NC, true, bad.clone()))), no, "{bad:?}");
    }
    // Con `minimum`: no se admite.
    let tree = wrap(der::SEQUENCE, &[wrap(0x82, b"example.com"), wrap(0x80, &[1])].concat());
    assert_eq!(with(|w| done(w.inter.set(NC, true, wrap(der::SEQUENCE, &wrap(der::CTX0, &tree))))), no);
    // Un intermedio emitido a si mismo queda fuera de las restricciones de arriba.
    let mut w = world();
    w.root.set(NC, true, only("example.com"));
    let [root, inter, _] = w.certs();
    let mut rollover = ca("Inter", "Inter", key(3));
    rollover.set(SAN, false, dns(&["other.test"]));
    let leaf = end("Inter", key(2)).der(key(3));
    assert!(verify(std::slice::from_ref(&root), &[leaf.clone(), rollover.der(key(1)), inter], HOST).is_ok());
}

#[test]
fn caminos_cruzados_desordenados_y_con_sobrantes() {
    let [root, inter, leaf] = world().certs();
    let other_root = ca("Other", "Other", key(4)).der(key(4));
    let stray = ca("Stray", "Nobody", key(5)).der(key(5));
    let sent = [leaf.clone(), stray.clone(), other_root.clone(), inter.clone(), inter.clone(), vec![0x30, 0]];
    assert!(verify(std::slice::from_ref(&root), &sent, HOST).is_ok());
    // Sin el intermedio, o sin ancla que valga.
    assert_eq!(verify(std::slice::from_ref(&root), std::slice::from_ref(&leaf), HOST), Err(ChainError::UnknownAuthority));
    assert_eq!(verify(std::slice::from_ref(&other_root), &[leaf.clone(), inter.clone(), root.clone()], HOST), Err(ChainError::UnknownAuthority));
    assert_eq!(verify(&[], &[leaf.clone(), inter.clone(), root.clone()], HOST), Err(ChainError::UnknownAuthority));
    // La raiz que manda el servidor no es de confianza por mandarla; autofirmada tampoco.
    let selfsigned = end(HOST, key(2)).der(key(2));
    assert_eq!(verify(std::slice::from_ref(&root), &[selfsigned], HOST), Err(ChainError::UnknownAuthority));
    // Firma cruzada: la misma CA emitida por una raiz caducada (ancla) y por la buena.
    let mut old = ca("Old", "Old", key(4));
    old.not_after = "260101000000Z";
    let old = old.der(key(4));
    let crossed = ca("Inter", "Old", key(1)).der(key(4));
    for sent in [[leaf.clone(), crossed.clone(), inter.clone()], [leaf.clone(), inter.clone(), crossed.clone()]] {
        let v = verify(&[old.clone(), root.clone()], &sent, HOST).unwrap();
        assert_eq!(v.chain.last(), Some(&root));
    }
    // Solo por la rama mala: se dice por que.
    assert_eq!(verify(std::slice::from_ref(&old), &[leaf.clone(), crossed.clone()], HOST), Err(ChainError::Expired));
    // El intermedio caducado y su renovacion con la misma clave.
    let mut stale = world().inter;
    stale.not_after = "260101000000Z";
    let v = verify(std::slice::from_ref(&root), &[leaf.clone(), stale.der(key(0)), inter.clone()], HOST).unwrap();
    assert_eq!(v.chain, vec![leaf.clone(), inter.clone(), root.clone()]);
    // Un ciclo entre dos CA sin ancla termina.
    let a = ca("A", "B", key(3)).der(key(4));
    let b = ca("B", "A", key(4)).der(key(3));
    let leaf = end("A", key(2)).der(key(3));
    assert_eq!(verify(&[root], &[leaf, a, b], HOST), Err(ChainError::UnknownAuthority));
}

/// Una cadena de `n` intermedios, la hoja primero en lo enviado.
fn deep(n: usize) -> (Vec<u8>, Vec<Vec<u8>>) {
    let root = ca("CA0", "CA0", key(0)).der(key(0));
    let mut sent = Vec::new();
    for i in 1..=n {
        sent.push(ca(&format!("CA{i}"), &format!("CA{}", i - 1), key(if i % 2 == 1 { 1 } else { 0 })).der(key(if i % 2 == 1 { 0 } else { 1 })));
    }
    sent.push(end(&format!("CA{n}"), key(2)).der(key(if n % 2 == 1 { 1 } else { 0 })));
    sent.reverse();
    (root, sent)
}

#[test]
fn topes() {
    let (root, sent) = deep(MAX_INTERMEDIATES);
    assert!(verify(&[root], &sent, HOST).is_ok());
    let (root, sent) = deep(MAX_INTERMEDIATES + 1);
    assert_eq!(verify(std::slice::from_ref(&root), &sent, HOST), Err(ChainError::UnknownAuthority));
    // Numero y tamano de lo enviado.
    let [root, inter, leaf] = world().certs();
    let mut sent = vec![leaf.clone(), inter.clone()];
    sent.resize(MAX_SENT, inter.clone());
    assert!(verify(std::slice::from_ref(&root), &sent, HOST).is_ok());
    sent.push(inter.clone());
    assert_eq!(verify(std::slice::from_ref(&root), &sent, HOST), Err(ChainError::Malformed));
    assert_eq!(verify(std::slice::from_ref(&root), &[leaf.clone(), vec![0; super::MAX_CERT + 1]], HOST), Err(ChainError::Malformed));
    assert_eq!(verify(std::slice::from_ref(&root), &[], HOST), Err(ChainError::Malformed));
    assert_eq!(verify(&[root], &[vec![0x30, 0]], HOST), Err(ChainError::Malformed));
}

#[test]
fn presupuesto_de_firmas() {
    // Quince CA que se llaman igual: con cada una de cuatro claves, una firmada por cada otra, y tres
    // repetidas con otro numero. Ningun camino llega a un ancla y las firmas por comprobar pasan del
    // tope.
    let root = ca("Root", "Root", key(0)).der(key(0));
    let keys = [1, 3, 4, 5];
    let mut sent = vec![end("Twin", key(2)).der(key(1))];
    for subject in keys {
        for signer in keys {
            if subject != signer {
                sent.push(ca("Twin", "Twin", key(subject)).der(key(signer)));
            }
        }
    }
    for subject in [1, 3, 4] {
        let mut s = ca("Twin", "Twin", key(subject));
        s.serial = vec![9];
        sent.push(s.der(key(5)));
    }
    assert_eq!(sent.len(), MAX_SENT);
    assert_eq!(verify(std::slice::from_ref(&root), &sent, HOST), Err(ChainError::TooComplex));
    // Catorce impostores con el mismo nombre delante del emisor bueno caben.
    let [root, inter, leaf] = world().certs();
    let mut sent = vec![leaf];
    for i in 0..14 {
        let mut s = ca("Inter", "Root", key(3 + i % 5));
        s.serial = vec![10 + i as u8];
        sent.push(s.der(key(3)));
    }
    sent.push(inter);
    assert!(verify(&[root], &sent, HOST).is_ok());
}

#[test]
fn presupuesto_de_nombres() {
    let root = ca("Root", "Root", key(0)).der(key(0));
    let run = |names: usize, trees: usize| {
        let excluded: Vec<Vec<u8>> = (0..trees).map(|i| format!("x{i}.test").into_bytes()).collect();
        let excluded: Vec<(u8, &[u8])> = excluded.iter().map(|v| (0x82, &v[..])).collect();
        let mut inter = ca("Inter", "Root", key(1));
        inter.set(NC, true, constraints(&[], &excluded));
        let mut leaf = end("Inter", key(2));
        let hosts: Vec<String> = std::iter::once(HOST.to_string()).chain((1..names).map(|i| format!("h{i}.example.com"))).collect();
        leaf.set(SAN, false, dns(&hosts.iter().map(String::as_str).collect::<Vec<_>>()));
        let spare = ca("Inter", "Root", key(1)).der(key(0));
        verify(std::slice::from_ref(&root), &[leaf.der(key(1)), inter.der(key(0)), spare], HOST).map(|_| ())
    };
    // Agotado el presupuesto no se prueba otro camino, aunque el segundo intermedio valdria.
    // El sujeto no tiene forma restringida, pero cuesta lo mismo mirarlo: (nombres + 1) * subarboles.
    assert_eq!(run(127, 512), Ok(()));
    assert_eq!(run(128, 512), Err(ChainError::TooComplex));
}

#[test]
fn anclas_de_un_fichero_pem() {
    let [root, inter, leaf] = world().certs();
    let other = ca("Other", "Other", key(4)).der(key(4));
    let pem = |der: &[u8]| {
        let text = crate::jwk::b64_encode(der).replace('-', "+").replace('_', "/");
        let lines: Vec<&str> = text.as_bytes().chunks(64).map(|c| std::str::from_utf8(c).unwrap()).collect();
        format!("-----BEGIN CERTIFICATE-----\r\n{}\n-----END CERTIFICATE-----\n", lines.join("\n"))
    };
    let file = format!("# comentario\n{}basura\n{}{}-----BEGIN CERTIFICATE-----\n!!!!\n-----END CERTIFICATE-----\n", pem(&root), pem(&other), pem(&root));
    let a = TrustAnchors::from_pem(file.as_bytes());
    assert_eq!(a.len(), 2);
    assert!(verify_server(&a, &[leaf, inter], Request { server_name: HOST, now: NOW, ocsp: None, scts: None }).is_ok());
    for empty in [&b""[..], b"hola", b"-----BEGIN CERTIFICATE-----\nAAAA\n", b"-----END CERTIFICATE-----\n"] {
        assert!(TrustAnchors::from_pem(empty).is_empty());
    }
    // Un `TRUSTED CERTIFICATE` de OpenSSL lleva sus propias marcas de desconfianza: no se toma.
    assert!(TrustAnchors::from_pem(pem(&root).replace("CERTIFICATE", "TRUSTED CERTIFICATE").as_bytes()).is_empty());
}

#[test]
fn nombre_para_mostrar() {
    assert_eq!(display_name(&name_of(&[(6, 0x13, "ES"), (10, 0x0C, "Acme"), (3, 0x0C, "a\u{202e}b\n")])), "CN=ab, O=Acme, C=ES");
    assert_eq!(display_name(&[1, 2, 3]), "");
}

/// Un solo atributo no puede parecer varios en la pagina de error: las comillas de Windows.
#[test]
fn nombre_para_mostrar_no_se_puede_falsificar() {
    let shown = |cn: &str| display_name(&name(cn));
    assert_eq!(shown("a.test, O=Banco"), "CN=\"a.test, O=Banco\"");
    for cn in ["a+b", "a=b", "a<b", "a>b", "#a", "a;b", " a", "a "] {
        assert_eq!(shown(cn), format!("CN=\"{cn}\""));
    }
    assert_eq!(shown("x \"y\""), "CN=\"x \"\"y\"\"\"");
    assert_eq!(shown("a b.test\\c"), "CN=a b.test\\c");
    assert_eq!(shown("a\u{2028}b\u{2029}c\u{61c}d"), "CN=abcd");
}

/// Lo que dice una respuesta OCSP de prueba.
#[derive(Clone)]
struct Answer {
    serial: Vec<u8>,
    status: (u8, Vec<u8>),
    this_update: &'static str,
    next_update: Option<&'static str>,
    certs: Vec<Vec<u8>>,
    /// Resumen del `CertID` (SHA-1 si no se dice).
    hash: Hash,
    response_status: u8,
    issuer_name: &'static str,
    issuer_key: usize,
    /// Ultimo byte del OID de `responseType`: 1 es la respuesta basica.
    kind: u8,
    /// Entradas detras de la primera: (numero de serie, estado).
    more: Vec<(u8, u8)>,
    /// `singleExtensions` de la primera entrada, sin su `[1]` (vacio: sin ellas).
    extensions: Vec<u8>,
}

const GOOD: u8 = 0x80;
const REVOKED: u8 = 0xA1;

fn answer(status: u8) -> Answer {
    let info = if status == REVOKED { wrap(0x18, b"20260501000000Z") } else { Vec::new() };
    Answer {
        serial: vec![5],
        status: (status, info),
        this_update: "20260531000000Z",
        next_update: Some("20260607000000Z"),
        certs: Vec::new(),
        hash: Hash::Sha1,
        response_status: 0,
        issuer_name: "Inter",
        issuer_key: 1,
        kind: 1,
        more: Vec::new(),
        extensions: Vec::new(),
    }
}

impl Answer {
    fn der(&self, signer: &Key) -> Vec<u8> {
        let issuer = name(self.issuer_name);
        let bytes = key(self.issuer_key).bytes();
        let oid: &[u8] = match self.hash {
            Hash::Sha1 => &[0x2b, 0x0e, 0x03, 0x02, 0x1a],
            Hash::Sha256 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01],
            Hash::Sha384 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02],
            Hash::Sha512 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03],
        };
        let (names, keys) = (fachada::hash(self.hash, &[&issuer]).unwrap(), fachada::hash(self.hash, &[&bytes]).unwrap());
        let entry = |serial: &[u8], status: &(u8, Vec<u8>), extensions: &[u8]| {
            let id = [wrap(der::SEQUENCE, &wrap(der::OID, oid)), wrap(der::OCTET_STRING, &names), wrap(der::OCTET_STRING, &keys), wrap(der::INTEGER, serial)]
                .concat();
            let mut single = [wrap(der::SEQUENCE, &id), wrap(status.0, &status.1), wrap(0x18, self.this_update.as_bytes())].concat();
            if let Some(n) = self.next_update {
                tlv(der::CTX0, &wrap(0x18, n.as_bytes()), &mut single);
            }
            if !extensions.is_empty() {
                tlv(der::CTX1, extensions, &mut single);
            }
            wrap(der::SEQUENCE, &single)
        };
        let mut responses = entry(&self.serial, &self.status, &self.extensions);
        for &(serial, status) in &self.more {
            responses.extend(entry(&[serial], &answer(status).status, &[]));
        }
        let data = [wrap(der::CTX1, &issuer), wrap(0x18, b"20260531000000Z"), wrap(der::SEQUENCE, &responses)].concat();
        let data = wrap(der::SEQUENCE, &data);
        let alg = signer.usual_alg();
        let mut basic = [data.clone(), algorithm(alg)].concat();
        der::bits(&signer.sign(alg, &data), &mut basic);
        if !self.certs.is_empty() {
            tlv(der::CTX0, &wrap(der::SEQUENCE, &self.certs.concat()), &mut basic);
        }
        let response =
            [wrap(der::OID, &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, self.kind]), wrap(der::OCTET_STRING, &wrap(der::SEQUENCE, &basic))].concat();
        let mut out = wrap(0x0A, &[self.response_status]);
        tlv(der::CTX0, &wrap(der::SEQUENCE, &response), &mut out);
        wrap(der::SEQUENCE, &out)
    }
}

/// La cadena de siempre con esa respuesta grapada: `Ok(true)` si confirma la vigencia.
fn stapled(response: &[u8]) -> Result<bool, ChainError> {
    let [root, inter, leaf] = world().certs();
    verify_server(&anchors(&[root]), &[leaf, inter], Request { server_name: HOST, now: NOW, ocsp: Some(response), scts: None }).map(|v| v.revocation_checked)
}

#[test]
fn ocsp_grapado() {
    let issuer = key(1);
    for hash in [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512] {
        assert_eq!(stapled(&Answer { hash, ..answer(GOOD) }.der(issuer)), Ok(true));
        assert_eq!(stapled(&Answer { hash, ..answer(REVOKED) }.der(issuer)), Err(ChainError::Revoked));
    }
    // Una revocacion vencida o sin `nextUpdate` sigue revocando.
    for next_update in [None, Some("20260531000001Z")] {
        assert_eq!(stapled(&Answer { next_update, ..answer(REVOKED) }.der(issuer)), Err(ChainError::Revoked));
    }
    // Lo que no vale no confirma nada ni rechaza.
    let ignored = [
        ("desconocido", answer(0x82).der(issuer)),
        ("vencida", Answer { next_update: Some("20260531235959Z"), ..answer(GOOD) }.der(issuer)),
        ("sin nextUpdate", Answer { next_update: None, ..answer(GOOD) }.der(issuer)),
        ("del futuro", Answer { this_update: "20260601000001Z", ..answer(GOOD) }.der(issuer)),
        ("de otro numero", Answer { serial: vec![6], ..answer(REVOKED) }.der(issuer)),
        ("de otro emisor (nombre)", Answer { issuer_name: "Other", ..answer(REVOKED) }.der(issuer)),
        ("de otro emisor (clave)", Answer { issuer_key: 4, ..answer(REVOKED) }.der(issuer)),
        ("firmada por otro", answer(REVOKED).der(key(4))),
        ("firmada por la raiz", answer(REVOKED).der(key(0))),
        ("de otro tipo", Answer { kind: 2, ..answer(REVOKED) }.der(issuer)),
        ("con error", Answer { response_status: 1, ..answer(REVOKED) }.der(issuer)),
        ("basura", vec![0x30, 0x01, 0x00]),
        ("vacia", Vec::new()),
    ];
    for (what, response) in ignored {
        assert_eq!(stapled(&response), Ok(false), "{what}");
    }
    let mut broken = answer(REVOKED).der(issuer);
    *broken.last_mut().unwrap() ^= 1;
    assert_eq!(stapled(&broken), Ok(false));
}

#[test]
fn ocsp_de_un_respondedor_delegado() {
    let responder = |purpose: &[u8]| {
        let mut s = spec("Responder", "Inter", key(5));
        s.set(EKU, false, purposes(&[purpose]));
        s
    };
    let run = |cert: Vec<u8>| stapled(&Answer { certs: vec![cert], ..answer(REVOKED) }.der(key(5)));
    let revoked = Err(ChainError::Revoked);
    assert_eq!(run(responder(OCSP_SIGNING).der(key(1))), revoked);
    // Sin el uso, de otro emisor, caducado, con una extension critica desconocida o firmado por otro.
    assert_eq!(run(responder(SERVER).der(key(1))), Ok(false));
    assert_eq!(run(responder(ANY).der(key(1))), Ok(false));
    assert_eq!(run(responder(OCSP_SIGNING).der(key(4))), Ok(false));
    let mut s = responder(OCSP_SIGNING);
    s.issuer = name("Other");
    assert_eq!(run(s.der(key(1))), Ok(false));
    let mut s = responder(OCSP_SIGNING);
    s.not_after = "260501000000Z";
    assert_eq!(run(s.der(key(1))), Ok(false));
    let mut s = responder(OCSP_SIGNING);
    s.not_before = "260701000000Z";
    assert_eq!(run(s.der(key(1))), Ok(false));
    let mut s = responder(OCSP_SIGNING);
    s.set(UNKNOWN, true, wrap(der::NULL, &[]));
    assert_eq!(run(s.der(key(1))), Ok(false));
    // Un respondedor bueno no avala una firma que no es suya.
    let cert = responder(OCSP_SIGNING).der(key(1));
    assert_eq!(stapled(&Answer { certs: vec![cert], ..answer(REVOKED) }.der(key(4))), Ok(false));
    // Sin el certificado del respondedor.
    assert_eq!(stapled(&answer(REVOKED).der(key(5))), Ok(false));
    // Solo se miran los cuatro primeros certificados de la respuesta.
    let behind = |junk: usize| {
        let mut certs = vec![responder(SERVER).der(key(1)); junk];
        certs.push(responder(OCSP_SIGNING).der(key(1)));
        stapled(&Answer { certs, ..answer(REVOKED) }.der(key(5)))
    };
    assert_eq!(behind(3), Err(ChainError::Revoked));
    assert_eq!(behind(4), Ok(false));
}

/// RFC 6960, 4.2.1: una entrada que revoque la hoja revoca, vaya donde vaya; las de otros
/// certificados no cuentan.
#[test]
fn ocsp_con_varias_entradas() {
    let run = |a: Answer| stapled(&a.der(key(1)));
    let revoked = Err(ChainError::Revoked);
    assert_eq!(run(Answer { more: vec![(5, REVOKED)], ..answer(GOOD) }), revoked);
    assert_eq!(run(Answer { more: vec![(5, GOOD)], ..answer(REVOKED) }), revoked);
    assert_eq!(run(Answer { more: vec![(6, REVOKED)], ..answer(GOOD) }), Ok(true));
    assert_eq!(run(Answer { serial: vec![6], more: vec![(5, GOOD)], ..answer(REVOKED) }), Ok(true));
    assert_eq!(run(Answer { serial: vec![6], more: vec![(7, REVOKED)], ..answer(GOOD) }), Ok(false));
}

/// La clave del respondedor delegado cumple el mismo minimo que las de la cadena.
#[test]
fn ocsp_de_un_respondedor_con_clave_corta() {
    let run = |k: &Key| {
        let mut s = spec("Responder", "Inter", k);
        s.set(EKU, false, purposes(&[OCSP_SIGNING]));
        stapled(&Answer { certs: vec![s.der(key(1))], ..answer(REVOKED) }.der(k))
    };
    assert_eq!(run(&Key::rsa(2048)), Err(ChainError::Revoked));
    assert_eq!(run(&Key::rsa(1024)), Ok(false));
}

#[test]
fn entrada_hostil_sin_panico() {
    let w = world();
    let [root, inter, leaf] = w.certs();
    let response = answer(GOOD).der(key(1));
    let trusted = anchors(std::slice::from_ref(&root));
    let mut x = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as usize
    };
    for _ in 0..1500 {
        let mut all = [leaf.clone(), inter.clone(), response.clone()];
        let which = next() % 3;
        for _ in 0..next() % 4 + 1 {
            let len = all[which].len();
            all[which][next() % len] ^= (next() % 255 + 1) as u8;
        }
        let [l, i, r] = all;
        let result = verify_server(&trusted, &[l.clone(), i.clone()], Request { server_name: HOST, now: NOW, ocsp: Some(&r), scts: None });
        // Un certificado cambiado nunca se acepta como el original.
        if l != leaf {
            assert!(result.is_err());
        }
    }
}

/// `Name` con un solo RDN de los atributos dados.
fn one_rdn(atvs: &[(u8, &str)]) -> Vec<u8> {
    let set: Vec<u8> = atvs.iter().flat_map(|&(a, v)| wrap(der::SEQUENCE, &[wrap(der::OID, &[0x55, 0x04, a]), wrap(0x0C, v.as_bytes())].concat())).collect();
    wrap(der::SEQUENCE, &wrap(0x31, &set))
}

#[test]
fn nombres_de_directorio_incompletos_o_mal_formados() {
    let run = |permitted: bool, base: &[u8], subject: Vec<u8>| {
        let tree = [(0xA4u8, base)];
        let (p, e) = if permitted { (&tree[..], &[][..]) } else { (&[][..], &tree[..]) };
        let mut w = world();
        w.inter.set(NC, true, constraints(p, e));
        w.leaf.subject = subject;
        w.run(HOST).map(|_| ())
    };
    let no = Err(ChainError::NameConstraints);
    let acme = name_of(&[(10, 0x0C, "Acme")]);
    let unit = name_of(&[(10, 0x0C, "Acme"), (11, 0x0C, "Web")]);
    // Menos RDN que la base no es estar dentro.
    assert_eq!(run(true, &unit, unit.clone()), Ok(()));
    assert_eq!(run(true, &unit, acme.clone()), no);
    assert_eq!(run(false, &unit, acme.clone()), Ok(()));
    // Un RDN con atributos de mas: no esta permitido y si excluido.
    let wide = one_rdn(&[(10, "Acme"), (3, HOST)]);
    assert_eq!(run(true, &acme, wide.clone()), no);
    assert_eq!(run(false, &acme, wide), no);
    // Un atributo con sobras, o una base que no se lee.
    let atv = [wrap(der::OID, &[0x55, 0x04, 10]), wrap(0x0C, b"Acme"), wrap(der::NULL, &[])].concat();
    let broken = wrap(der::SEQUENCE, &wrap(0x31, &wrap(der::SEQUENCE, &atv)));
    for permitted in [false, true] {
        assert_eq!(run(permitted, &acme, broken.clone()), no, "{permitted}");
        assert_eq!(run(permitted, &broken, acme.clone()), no, "{permitted}");
    }
}

/// `levels` CA en fila, cada una repetida `copies` veces (iguales, o con distinto numero de serie) y
/// la de arriba emitida por nadie conocido. Lo enviado, la hoja primero.
fn ladder(levels: usize, copies: u8, distinct: bool) -> Vec<Vec<u8>> {
    let mut sent = vec![end("L1", key(2)).der(key(3))];
    for level in 1..=levels {
        let issuer = if level == levels { "Nobody".to_string() } else { format!("L{}", level + 1) };
        for copy in 0..copies {
            let mut s = ca(&format!("L{level}"), &issuer, key(3));
            s.serial = vec![10 + if distinct { copy } else { 0 }];
            // La firma ECDSA cambia cada vez: la copia igual se toma de la anterior.
            if distinct || copy == 0 {
                sent.push(s.der(key(3)));
            } else {
                sent.push(sent[sent.len() - 1].clone());
            }
        }
    }
    sent
}

#[test]
fn repetidos_ciclos_y_tope_de_pasos() {
    let root = ca("Root", "Root", key(0)).der(key(0));
    let run = |sent: &[Vec<u8>]| verify(std::slice::from_ref(&root), sent, HOST).map(|_| ());
    // Los repetidos no cuentan: cinco pasos.
    assert_eq!(run(&ladder(5, 3, false)), Err(ChainError::UnknownAuthority));
    // Variantes distintas: 363 pasos con solo 13 firmas.
    assert_eq!(run(&ladder(5, 3, true)), Err(ChainError::TooComplex));
    // Dos CA que se firman entre si, con tres variantes de cada una: ninguna se repite en un camino.
    let mut sent = vec![end("A", key(2)).der(key(3))];
    for (subject, issuer, own, signer) in [("A", "B", 3, 4), ("B", "A", 4, 3)] {
        for serial in 0..3 {
            let mut s = ca(subject, issuer, key(own));
            s.serial = vec![10 + serial];
            sent.push(s.der(key(signer)));
        }
    }
    assert_eq!(run(&sent), Err(ChainError::UnknownAuthority));
}

#[test]
fn tope_de_firmas_antes_que_el_de_pasos() {
    // Siete variantes de un intermedio y cinco claves para el de arriba: 36 firmas en 42 pasos.
    let root = ca("Root", "Root", key(0)).der(key(0));
    let mut sent = vec![end("L1", key(2)).der(key(1))];
    for serial in 0..7 {
        let mut s = ca("L1", "L2", key(1));
        s.serial = vec![10 + serial];
        sent.push(s.der(key(3)));
    }
    for i in 3..8 {
        sent.push(ca("L2", "Nobody", key(i)).der(key(0)));
    }
    assert_eq!(verify(&[root], &sent, HOST), Err(ChainError::TooComplex));
}

#[test]
fn el_error_es_el_del_camino_que_mas_cerca_quedo() {
    let [root, _, leaf] = world().certs();
    let mut stale = world().inter;
    stale.not_after = "260101000000Z";
    let mut purpose = world().inter;
    purpose.set(EKU, false, purposes(&[CLIENT]));
    let (stale, purpose) = (stale.der(key(0)), purpose.der(key(0)));
    for sent in [[leaf.clone(), stale.clone(), purpose.clone()], [leaf.clone(), purpose.clone(), stale.clone()]] {
        assert_eq!(verify(std::slice::from_ref(&root), &sent, HOST), Err(ChainError::Expired));
    }
    // El nombre que no casa dice mas que un intermedio que no sirve.
    let inter = world().inter.der(key(0));
    assert_eq!(verify(&[root], &[leaf, purpose, inter], "other.test"), Err(ChainError::NameMismatch));
}

#[test]
fn ed25519_sin_parametros() {
    let oid = wrap(der::OID, &[0x2b, 0x65, 0x70]);
    assert!(signature_alg_of(&oid).is_some());
    assert!(signature_alg_of(&[oid, wrap(der::NULL, &[])].concat()).is_none());
    let public = Key::ed().bytes();
    assert!(CertKey::from_spki(&pkix::spki(&[0x2b, 0x65, 0x70], None, &public)).is_some());
    assert!(CertKey::from_spki(&pkix::spki(&[0x2b, 0x65, 0x70], Some((der::NULL, &[])), &public)).is_none());
}

#[test]
fn tope_de_anclas() {
    let mut der = ca("Root", "Root", key(0)).der(key(0));
    let n = der.len();
    let mut anchors = TrustAnchors::new();
    // Leer no comprueba la firma: cambiar sus ultimos bytes da anclas distintas.
    for i in 0..MAX_ANCHORS as u32 {
        der[n - 4..].copy_from_slice(&i.to_be_bytes());
        assert!(anchors.add(der.clone()), "{i}");
    }
    der[n - 4..].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(!anchors.add(der));
    assert_eq!(anchors.len(), MAX_ANCHORS);
}

/// RFC 5280, 6.1.4: lo que permite cada CA del camino se cruza, no se sustituye.
#[test]
fn restricciones_de_varias_ca_a_la_vez() {
    let run = |root: &str, inter: &str| {
        let only = |n: &str| constraints(&[(0x82, n.as_bytes())], &[]);
        with(|w| {
            w.root.set(NC, true, only(root));
            w.inter.set(NC, true, only(inter));
        })
    };
    assert_eq!(run("example.com", HOST), Ok(()));
    assert_eq!(run(HOST, "example.com"), Ok(()));
    assert_eq!(run("example.com", "other.test"), Err(ChainError::NameConstraints));
    assert_eq!(run("other.test", "example.com"), Err(ChainError::NameConstraints));
}

/// RFC 9525: un `dNSName` con NUL, espacios o bytes no ASCII no casa; una IP literal solo casa con
/// `iPAddress`, y un nombre solo con `dNSName`.
#[test]
fn nombres_con_bytes_raros_y_direcciones_ip() {
    let run = |tag: u8, value: &[u8], host: &str| {
        let mut w = world();
        w.leaf.set(SAN, false, alt(&[(tag, value)]));
        w.run(host).map(|_| ())
    };
    let no = Err(ChainError::NameMismatch);
    let bad: [&[u8]; 6] =
        [b"www.example.com\0.attacker.test", b"www.example.com\0", b"*.example.com\0", b"www.example.com ", "www.\u{435}xample.com".as_bytes(), b"*"];
    for value in bad {
        assert_eq!(run(0x82, value, HOST), no, "{value:?}");
    }
    let ip = [10, 1, 2, 3];
    assert_eq!(run(0x87, &ip, "10.1.2.3"), Ok(()));
    assert_eq!(run(0x82, b"10.1.2.3", "10.1.2.3"), no);
    assert_eq!(run(0x87, &ip, "::ffff:10.1.2.3"), no);
    assert_eq!(run(0x87, &ip, HOST), no);
}

/// RFC 7633: una hoja que pide "must-staple" solo vale con una respuesta grapada buena.
#[test]
fn must_staple() {
    const FEATURE: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x18];
    let features = |list: &[u8]| wrap(der::SEQUENCE, &list.iter().flat_map(|&f| wrap(der::INTEGER, &[f])).collect::<Vec<_>>());
    let run = |value: Vec<u8>, critical: bool, response: Option<&[u8]>| {
        let mut w = world();
        w.leaf.set(FEATURE, critical, value);
        let [root, inter, leaf] = w.certs();
        verify_server(&anchors(&[root]), &[leaf, inter], Request { server_name: HOST, now: NOW, ocsp: response, scts: None }).map(|v| v.revocation_checked)
    };
    let good = answer(GOOD).der(key(1));
    let stale = Answer { next_update: Some("20260531235959Z"), ..answer(GOOD) }.der(key(1));
    let unknown = answer(0x82).der(key(1));
    for (value, critical) in [(features(&[5]), false), (features(&[17, 5]), false), (features(&[5]), true)] {
        for response in [None, Some(&stale[..]), Some(&unknown[..]), Some(&[0x30, 0x00][..])] {
            assert_eq!(run(value.clone(), critical, response), Err(ChainError::MissingStaple), "{value:?} {response:?}");
        }
        assert_eq!(run(value.clone(), critical, Some(&good)), Ok(true));
        assert_eq!(run(value, critical, Some(&answer(REVOKED).der(key(1)))), Err(ChainError::Revoked));
    }
    // Lo que no se entiende se trata como si la pidiera; otra caracteristica sola (status_request_v2), no.
    assert_eq!(run(vec![0x02, 0x01, 0x05], false, None), Err(ChainError::MissingStaple));
    assert_eq!(run(features(&[17]), false, None), Ok(false));
}

/// CA/B Forum, 6.3.2: una hoja bajo un ancla publica no vale mas de lo permitido, diga ella lo que
/// diga; bajo una del administrador, aunque diga ser publica, si.
#[test]
fn validez_maxima_solo_a_las_publicas() {
    const POLICIES: &[u8] = &[0x55, 0x1d, 0x20];
    const SCT: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0xd6, 0x79, 0x02, 0x04, 0x02];
    let policies = |oid: &[u8]| wrap(der::SEQUENCE, &wrap(der::SEQUENCE, &wrap(der::OID, oid)));
    // 201 dias desde el 2026-04-01: pasa del tope de 200.
    let run = |public: bool, not_after: &'static str, mark: Option<(&'static [u8], Vec<u8>)>| {
        let mut w = world();
        w.leaf.not_before = "260401000000Z";
        w.leaf.not_after = not_after;
        if let Some((oid, value)) = mark {
            done(w.leaf.set(oid, false, value));
        }
        let [root, inter, leaf] = w.certs();
        let mut a = TrustAnchors::new();
        assert!(if public { a.add_public(root.into(), None) } else { a.add(root) });
        verify_server(&a, &[leaf, inter], Request { server_name: HOST, now: NOW, ocsp: None, scts: None }).map(|_| ())
    };
    let long = "261019000000Z";
    let dv: &[u8] = &[0x67, 0x81, 0x0c, 0x01, 0x02, 0x01];
    let own: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x15];
    let marks = [None, Some((POLICIES, policies(dv))), Some((POLICIES, policies(own))), Some((SCT, wrap(der::OCTET_STRING, &[0, 0])))];
    for mark in marks {
        assert_eq!(run(true, long, mark.clone()), Err(ChainError::ValidityTooLong), "{mark:?}");
        assert_eq!(run(true, "261018000000Z", mark.clone()), Ok(()), "{mark:?}");
        assert_eq!(run(false, long, mark.clone()), Ok(()), "{mark:?}");
    }
}
