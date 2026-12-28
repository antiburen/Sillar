//! La cadena de certificados contra x509-limbo (casos de servidor: perfil web). La suite no va en el
//! arbol: `SILLAR_LIMBO_DIR` apunta a la carpeta con `limbo.json`. Imprime `SUITE x509-limbo <clave>
//! <valor>` y cada caso en el que no se coincide, y falla si alguno no esta explicado en [`KNOWN`].
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::Path;

use sillar_crypto::x509::chain::{Request, TrustAnchors, verify_server};

#[allow(dead_code)]
#[path = "comun/vectores.rs"]
mod vectores;
use vectores::{J, load, omitida};

const CRL: &str = "no se leen CRL ni hay consultas de revocacion: solo la respuesta OCSP grapada";
const CN: &str = "el `CN` no se mira (RFC 9525 y Chrome); que repita el SAN es obligacion de quien emite";
const AKI: &str = "`authorityKeyIdentifier` y `subjectKeyIdentifier` solo ayudan a encontrar el emisor, que decide la firma; la ruta de RFC 5280, 6, no los exige y Chrome tampoco";
const EKU: &str = "la hoja autoriza `serverAuth` (o no restringe usos, como admite RFC 5280); el resto son reglas de emision de CA/B";
const RSA8: &str = "un modulo de mas de 2048 bits que no es multiplo de 8 no es mas debil; Chrome lo admite";
const CRIT: &str = "la extension se aplica igual sea critica o no; la marca es para quien no la entiende";
const GUION: &str = "`_` en un nombre: se compara exacto, no amplia a quien vale el certificado; Chrome lo admite";
const DEPTH: &str = "`max_chain_depth` es un parametro del arnes de la suite, no una regla del certificado; el tope propio es `MAX_INTERMEDIATES`";
const SENT: &str = "envia 36 certificados y el tope es 16 (el mismo que el TLS propio y el camino de Windows)";
const CALEAF: &str = "la hoja es una CA: se rechaza, como pide el perfil web";
const NOSAN: &str = "la hoja solo tiene un `directoryName`: sin `dNSName` ni `iPAddress` no vale para ningun servidor";
const MLDSA: &str = "ML-DSA no esta implementado";

/// Discrepancias conocidas: (caso, `true` si aceptamos lo que la suite rechaza, por que).
const KNOWN: &[(&str, bool, &str)] = &[
    ("rfc5280::crl::crl-invalid-signature", true, CRL),
    ("rfc5280::crl::crl-unknown-critical-extension", true, CRL),
    ("rfc5280::crl::crl-validity-no-overlap", true, CRL),
    ("rfc5280::crl::crl-wrong-signing-key", true, CRL),
    ("rfc5280::crl::crlnumber-critical", true, CRL),
    ("rfc5280::crl::crlnumber-missing", true, CRL),
    ("rfc5280::crl::entry-unknown-critical-extension", true, CRL),
    ("rfc5280::crl::entry-unknown-noncritical-extension", true, CRL),
    ("rfc5280::crl::issuer-missing-crlsign", true, CRL),
    ("rfc5280::crl::next-update-in-past", true, CRL),
    ("rfc5280::crl::revocation-date-before-not-before", true, CRL),
    ("rfc5280::crl::revocation-date-in-future", true, CRL),
    ("rfc5280::crl::revoked-certificate-with-crl", true, CRL),
    ("rfc5280::crl::this-update-in-future", true, CRL),
    ("webpki::crl::crl-duplicate-revoked-serial", true, CRL),
    ("webpki::cn::case-mismatch", true, CN),
    ("webpki::cn::ipv4-hex-mismatch", true, CN),
    ("webpki::cn::ipv4-leading-zeros-mismatch", true, CN),
    ("webpki::cn::ipv6-non-rfc5952-mismatch", true, CN),
    ("webpki::cn::ipv6-uncompressed-mismatch", true, CN),
    ("webpki::cn::ipv6-uppercase-mismatch", true, CN),
    ("webpki::cn::not-in-san", true, CN),
    ("webpki::cn::punycode-not-in-san", true, CN),
    ("webpki::cn::utf8-vs-punycode-mismatch", true, CN),
    ("rfc5280::aki::cross-signed-root-missing-aki", true, AKI),
    ("rfc5280::aki::intermediate-missing-aki", true, AKI),
    ("rfc5280::aki::leaf-missing-aki", true, AKI),
    ("rfc5280::ski::intermediate-missing-ski", true, AKI),
    ("rfc5280::ski::root-missing-ski", true, AKI),
    ("webpki::aki::root-with-aki-all-fields", true, AKI),
    ("webpki::aki::root-with-aki-authoritycertissuer", true, AKI),
    ("webpki::aki::root-with-aki-authoritycertserialnumber", true, AKI),
    ("webpki::aki::root-with-aki-missing-keyidentifier", true, AKI),
    ("webpki::aki::root-with-aki-ski-mismatch", true, AKI),
    ("webpki::eku::ee-anyeku", true, EKU),
    ("webpki::eku::ee-critical-eku", true, EKU),
    ("webpki::eku::ee-without-eku", true, EKU),
    ("webpki::eku::root-has-eku", true, EKU),
    ("webpki::forbidden-rsa-key-not-divisible-by-8-in-leaf", true, RSA8),
    ("webpki::forbidden-rsa-not-divisible-by-8-in-root", true, RSA8),
    ("rfc5280::nc::permitted-dns-match-noncritical", true, CRIT),
    ("rfc5280::root-non-critical-basic-constraints", true, CRIT),
    ("webpki::san::san-critical-with-nonempty-subject", true, CRIT),
    ("rfc5280::san::underscore-dns", true, GUION),
    ("pathlen::max-chain-depth-0-exhausted", true, DEPTH),
    ("pathlen::max-chain-depth-1-exhausted", true, DEPTH),
    ("bettertls::pathbuilding::tc61", false, SENT),
    ("bettertls::pathbuilding::tc62", false, SENT),
    ("bettertls::pathbuilding::tc63", false, SENT),
    ("bettertls::pathbuilding::tc64", false, SENT),
    ("bettertls::pathbuilding::tc65", false, SENT),
    ("bettertls::pathbuilding::tc66", false, SENT),
    ("bettertls::pathbuilding::tc67", false, SENT),
    ("bettertls::pathbuilding::tc68", false, SENT),
    ("pathlen::validation-ignores-pathlen-in-leaf", false, CALEAF),
    ("rfc5280::ca-as-leaf", false, CALEAF),
    ("rfc5280::nc::permitted-dn-match", false, NOSAN),
    ("rfc9881::ml-dsa-44", false, MLDSA),
    ("rfc9881::ml-dsa-65", false, MLDSA),
    ("rfc9881::ml-dsa-87", false, MLDSA),
];

/// Segundos Unix de `AAAA-MM-DDTHH:MM:SS[.f]` en UTC (`Z` o `+00:00`).
fn instant(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    assert!(s.ends_with('Z') || s.ends_with("+00:00"), "zona no prevista: {s}");
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?)
}

fn der_of(pem: &str) -> Vec<u8> {
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    sillar_url::data::base64(body.as_bytes()).unwrap_or_default()
}

fn strings<'a>(case: &'a J, key: &str) -> impl Iterator<Item = &'a str> {
    case.arr(key).iter().filter_map(|j| match j {
        J::Str(s) => Some(&s[..]),
        _ => None,
    })
}

#[test]
fn limbo() {
    let Ok(dir) = std::env::var("SILLAR_LIMBO_DIR") else {
        omitida("sin SILLAR_LIMBO_DIR");
        return;
    };
    let doc = load(Path::new(&dir), "limbo.json").expect("limbo.json ilegible");
    let (mut agree, mut client, mut total) = (0u32, 0u32, 0u32);
    // (identificador, aceptado por error) -> detalle.
    let mut differ: BTreeMap<(String, bool), String> = BTreeMap::new();
    for case in doc.arr("testcases") {
        if case.s("validation_kind") != "SERVER" {
            client += 1;
            continue;
        }
        total += 1;
        let id = case.s("id").to_string();
        let mut anchors = TrustAnchors::new();
        for pem in strings(case, "trusted_certs") {
            anchors.add(der_of(pem));
        }
        let mut sent = vec![der_of(case.s("peer_certificate"))];
        sent.extend(strings(case, "untrusted_intermediates").map(der_of));
        let now = match case.get("validation_time") {
            Some(J::Str(s)) => instant(s).expect("fecha"),
            _ => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64,
        };
        // Sin nombre esperado no hay conexion que comprobar: se pide uno que ningun certificado tiene.
        let host = case.get("expected_peer_name").map_or("", |n| n.s("value"));
        let result = verify_server(&anchors, &sent, Request { server_name: host, now, ocsp: None, scts: None });
        let expected = match case.s("expected_result") {
            "SUCCESS" => true,
            "FAILURE" => false,
            other => panic!("{id}: resultado {other}"),
        };
        if result.is_ok() == expected {
            agree += 1;
        } else {
            let detail = match result {
                Ok(v) => format!("aceptada con {} certificados", v.chain.len()),
                Err(e) => format!("{e:?}"),
            };
            differ.insert((id, !expected), detail);
        }
    }
    let accepted_wrongly = differ.keys().filter(|(_, a)| *a).count();
    println!("SUITE x509-limbo casos {total}");
    println!("SUITE x509-limbo coinciden {agree}");
    println!("SUITE x509-limbo aceptados-que-rechaza {accepted_wrongly}");
    println!("SUITE x509-limbo rechazados-que-acepta {}", differ.len() - accepted_wrongly);
    println!("casos de cliente fuera del perfil: {client}");
    for ((id, accepted), detail) in &differ {
        let why = KNOWN.iter().find(|(k, a, _)| k == id && a == accepted).map_or("SIN EXPLICAR", |k| k.2);
        println!("{} {id}: {detail}. {why}", if *accepted { "ACEPTA" } else { "RECHAZA" });
    }
    assert!(total > 9000, "suite incompleta: {total}");
    let known: Vec<(String, bool)> = KNOWN.iter().map(|(id, a, _)| (id.to_string(), *a)).collect();
    let new: Vec<_> = differ.keys().filter(|k| !known.contains(k)).collect();
    let gone: Vec<_> = known.iter().filter(|k| !differ.contains_key(*k)).collect();
    assert!(new.is_empty() && gone.is_empty(), "sin explicar: {new:?}; ya no discrepan: {gone:?}");
}
