//! Lo que solo obliga a las CA publicas (vida maxima, fecha de desconfianza y Certificate
//! Transparency), lo marcado como no fiable y como se junta la lista propia con la del sistema.

use std::borrow::Cow;

use sillar_sys::tls::TrustFiles;

use super::*;
use crate::prim::sha2::Sha256;
use crate::x509::ct::{CtLog, CtLogs, LogState};
use crate::x509::local;
use crate::x509::roots::{Authority, Distrusted, List, trust_anchors};

/// `notBefore` de las hojas de `world`: 2026-01-01 00:00 UTC.
const ISSUED: i64 = 1_767_225_600;

fn public(list: &[(&[u8], Option<i64>)]) -> TrustAnchors {
    let mut a = TrustAnchors::new();
    for &(der, after) in list {
        assert!(a.add_public(Cow::Owned(der.to_vec()), after));
    }
    a
}

fn check(a: &TrustAnchors, sent: &[Vec<u8>]) -> Result<Verified, ChainError> {
    verify_server(a, sent, Request { server_name: HOST, now: NOW, ocsp: None, scts: None })
}

fn outcome(a: &TrustAnchors, sent: &[Vec<u8>]) -> Result<(), ChainError> {
    check(a, sent).map(|_| ())
}

#[test]
fn hoja_emitida_despues_de_la_fecha_de_su_autoridad() {
    let [root, inter, leaf] = world().certs();
    let sent = [leaf, inter];
    let run = |after| outcome(&public(&[(&root, after)]), &sent);
    assert_eq!(run(None), Ok(()));
    assert_eq!(run(Some(ISSUED + 1)), Ok(()));
    // La fecha misma todavia vale: solo lo emitido despues.
    assert_eq!(run(Some(ISSUED)), Ok(()));
    assert_eq!(run(Some(ISSUED - 1)), Err(ChainError::DistrustedAfter));
    // Cuenta la hoja, no el intermedio (emitido el mismo dia que antes).
    let mut w = world();
    w.leaf.not_before = "251201000000Z";
    let [root, inter, leaf] = w.certs();
    assert_eq!(outcome(&public(&[(&root, Some(ISSUED - 1))]), &[leaf, inter]), Ok(()));
}

#[test]
fn si_hay_otra_cadena_valida_vale() {
    let [root, inter, leaf] = world().certs();
    let new_root = ca("Root2", "Root2", key(3)).der(key(3));
    // La raiz con fecha, firmada ademas por otra que no la tiene.
    let cross = ca("Root", "Root2", key(0)).der(key(3));
    let a = public(&[(&root, Some(ISSUED - 1)), (&new_root, None)]);
    let v = check(&a, &[leaf.clone(), inter.clone(), cross]).unwrap();
    assert_eq!(v.chain.last(), Some(&new_root));
    assert_eq!(outcome(&a, &[leaf.clone(), inter.clone()]), Err(ChainError::DistrustedAfter));
    // Con otro camino caducado, el motivo sigue siendo el de la cadena que cumple todo lo demas.
    let mut old = ca("Root", "Root2", key(0));
    old.not_after = "260201000000Z";
    assert_eq!(outcome(&a, &[leaf, inter, old.der(key(3))]), Err(ChainError::DistrustedAfter));
}

/// Los nombres que se imponen a una autoridad valen como si los llevara su certificado, tambien si
/// cuelga de otra.
#[test]
fn nombres_impuestos_a_una_autoridad() {
    const TR: &[u8] = &[0x30, 0x08, 0xA0, 0x06, 0x30, 0x04, 0x82, 0x02, b't', b'r'];
    const COM: &[u8] = &[0x30, 0x09, 0xA0, 0x07, 0x30, 0x05, 0x82, 0x03, b'c', b'o', b'm'];
    let [root, inter, leaf] = world().certs();
    let sent = [leaf, inter];
    let with = |k: usize, names: &'static [u8]| {
        let mut a = public(&[(&root, None)]);
        a.impose_names(&key(k).spki(), names);
        outcome(&a, &sent)
    };
    assert!(HOST.ends_with(".com"));
    for k in 0..2 {
        assert_eq!(with(k, COM), Ok(()), "{k}");
        assert_eq!(with(k, TR), Err(ChainError::NameConstraints), "{k}");
    }
    assert_eq!(with(3, TR), Ok(()));
}

#[test]
fn claves_y_numeros_de_serie_no_fiables() {
    let [root, inter, leaf] = world().certs();
    let sent = [leaf, inter];
    let with = |mark: &dyn Fn(&mut TrustAnchors)| {
        let mut a = public(&[(&root, None)]);
        mark(&mut a);
        outcome(&a, &sent)
    };
    for k in 0..3 {
        assert_eq!(with(&|a| a.distrust_key(&key(k).spki())), Err(ChainError::Distrusted), "{k}");
    }
    assert_eq!(with(&|a| a.distrust_key(&key(3).spki())), Ok(()));
    assert_eq!(with(&|a| a.distrust_serial(&name("Inter"), &[5])), Err(ChainError::Distrusted));
    assert_eq!(with(&|a| a.distrust_serial(&name("Root"), &[5])), Err(ChainError::Distrusted));
    assert_eq!(with(&|a| a.distrust_serial(&name("Root"), &[6])), Ok(()));
    assert_eq!(with(&|a| a.distrust_serial(&name("Otra"), &[5])), Ok(()));
    // Otro intermedio con el mismo nombre y clave y otro numero de serie da un camino bueno.
    let mut w = world();
    w.root.serial = vec![7];
    let [root, inter, leaf] = w.certs();
    let mut again = w.inter.clone();
    again.serial = vec![6];
    let mut a = public(&[(&root, None)]);
    a.distrust_serial(&name("Root"), &[5]);
    assert_eq!(outcome(&a, &[leaf.clone(), inter.clone()]), Err(ChainError::Distrusted));
    assert_eq!(outcome(&a, &[leaf, inter, again.der(key(0))]), Ok(()));
}

// ---------------------------------------------------------------- la lista y el sistema

fn pem(label: &str, der: &[u8]) -> String {
    let text = crate::jwk::b64_encode(der).replace('-', "+").replace('_', "/");
    let lines: Vec<&str> = text.as_bytes().chunks(64).map(|c| std::str::from_utf8(c).unwrap()).collect();
    format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
}

fn percent(data: &[u8]) -> String {
    data.iter().map(|b| format!("%{b:02x}")).collect()
}

fn object(lines: &str) -> String {
    format!("[p11-kit-object-v1]\n{lines}\n")
}

/// Las raices de la prueba: dos de la lista ("Root", la de `world`, y "Public2") y una del
/// administrador.
struct Roots {
    one: Vec<u8>,
    two: Vec<u8>,
    own: Vec<u8>,
}

fn three() -> Roots {
    let [one, ..] = world().certs();
    Roots { one, two: ca("Public2", "Public2", key(3)).der(key(3)), own: ca("Own", "Own", key(4)).der(key(4)) }
}

fn list(r: &Roots) -> List<'static> {
    let one = Authority { der: r.one.clone().leak(), distrust_after: None };
    List { trusted: vec![one, Authority { der: r.two.clone().leak(), distrust_after: Some(ISSUED) }], distrusted: Vec::new() }
}

fn files(change: impl FnOnce(&mut TrustFiles)) -> TrustFiles {
    let mut f = TrustFiles::default();
    change(&mut f);
    f
}

/// (anclas, publicas).
fn count(f: &TrustFiles) -> (usize, usize) {
    let a = trust_anchors(&list(&three()), f);
    (a.len(), a.public_len())
}

/// La cadena de `world` (bajo "Root") con las anclas que salen de esos ficheros.
fn world_under(f: &TrustFiles) -> Result<(), ChainError> {
    let [_, inter, leaf] = world().certs();
    outcome(&trust_anchors(&list(&three()), f), &[leaf, inter])
}

#[test]
fn la_distribucion_quita_y_el_administrador_anade() {
    let r = three();
    let bundle = |certs: &[&Vec<u8>]| Some(certs.iter().map(|c| pem("CERTIFICATE", c)).collect::<String>().into_bytes());
    // Sin fichero, la lista propia.
    assert_eq!(count(&files(|_| {})), (2, 2));
    assert_eq!(world_under(&files(|_| {})), Ok(()));
    // Con el, solo las de la lista que sigan en el; lo demas que traiga no cuenta.
    assert_eq!(count(&files(|f| f.bundle = bundle(&[&r.two, &r.own]))), (1, 1));
    assert_eq!(world_under(&files(|f| f.bundle = bundle(&[&r.two, &r.own]))), Err(ChainError::UnknownAuthority));
    assert_eq!(world_under(&files(|f| f.bundle = bundle(&[&r.one]))), Ok(()));
    assert_eq!(count(&files(|f| f.bundle = bundle(&[]))), (0, 0));
    // La del administrador, en PEM o en DER, no es publica.
    for own in [pem("CERTIFICATE", &r.own).into_bytes(), r.own.clone()] {
        assert_eq!(count(&files(|f| f.added = vec![own])), (3, 2));
    }
    // Una de la lista que el administrador vuelve a poner sigue siendo publica.
    let again = files(|f| {
        f.bundle = bundle(&[]);
        f.added = vec![r.one.clone()];
    });
    assert_eq!(count(&again), (1, 1));
}

#[test]
fn lo_no_fiable_no_vale_nunca() {
    let r = three();
    let spki = key(0).spki();
    let cert_of_one = pem("CERTIFICATE", &r.one);
    let distrusted = object(&format!("class: certificate\nx-distrusted: true\n{cert_of_one}"));
    let by_serial = object(&format!(
        "class: nss-trust\ntrust-server-auth: nss-not-trusted\nissuer: \"{}\"\nserial-number: \"{}\"",
        percent(&name("Root")),
        percent(&wrap(der::INTEGER, &[5]))
    ));
    let by_key = object(&format!("x-distrusted: true\n{}", pem("PUBLIC KEY", &spki)));
    let rejected = wrap(der::SEQUENCE, &wrap(der::CTX0, &wrap(der::OID, SERVER)));
    let openssl = pem("TRUSTED CERTIFICATE", &[&r.one[..], &rejected].concat());
    for text in [&distrusted, &by_serial, &by_key, &openssl] {
        for place in 0..2 {
            let f = files(|f| if place == 0 { f.marked = vec![text.clone().into_bytes()] } else { f.added_marked = vec![text.clone().into_bytes()] });
            assert_eq!(world_under(&f), Err(ChainError::Distrusted), "{place} {text}");
        }
    }
    // En una carpeta de no fiables basta el certificado.
    for blocked in [r.one.clone(), cert_of_one.clone().into_bytes()] {
        assert_eq!(world_under(&files(|f| f.blocked = vec![blocked])), Err(ChainError::Distrusted));
    }
    // En los ficheros marcados de la distribucion, lo que no esta marcado como no fiable ni quita ni da.
    let plain = files(|f| f.marked = vec![cert_of_one.clone().into_bytes(), object(&format!("trusted: true\n{}", pem("CERTIFICATE", &r.own))).into_bytes()]);
    assert_eq!(count(&plain), (2, 2));
    assert_eq!(world_under(&plain), Ok(()));
    // Tampoco lo que la propia lista marca.
    let mut with_marks = list(&r);
    with_marks.distrusted = vec![Distrusted::Key(spki.clone().leak())];
    let [_, inter, leaf] = world().certs();
    let sent = [leaf, inter];
    assert_eq!(outcome(&trust_anchors(&with_marks, &TrustFiles::default()), &sent), Err(ChainError::Distrusted));
    with_marks.distrusted = vec![Distrusted::Serial(name("Root").leak(), &[5])];
    assert_eq!(outcome(&trust_anchors(&with_marks, &TrustFiles::default()), &sent), Err(ChainError::Distrusted));
}

#[test]
fn lo_no_fiable_quita_la_clave_aunque_no_sea_un_certificado_estricto() {
    let r = three();
    // Solo la parte firmada, sin firma: no es un certificado, pero la clave se lee.
    let body = der::single(&r.one, der::SEQUENCE).unwrap();
    let mut rest = der::Reader::new(body);
    rest.expect(der::SEQUENCE).unwrap();
    let odd = wrap(der::SEQUENCE, &body[..body.len() - rest.remaining().len()]);
    assert!(Certificate::parse(&odd).is_err());
    let marked = object(&format!("x-distrusted: true\n{}", pem("CERTIFICATE", &odd)));
    for f in [files(|f| f.blocked = vec![pem("CERTIFICATE", &odd).into_bytes()]), files(|f| f.marked = vec![marked.clone().into_bytes()])] {
        assert_eq!(world_under(&f), Err(ChainError::Distrusted));
        assert!(!trust_anchors(&list(&r), &f).is_unreadable());
    }
    // Si ni la clave se lee, queda dicho, y con esas anclas no se conecta.
    let unreadable = files(|f| f.blocked = vec![pem("CERTIFICATE", b"ilegible").into_bytes()]);
    assert!(trust_anchors(&list(&r), &unreadable).is_unreadable());
}

#[test]
fn marcas_de_confianza_del_administrador() {
    let r = three();
    let own = pem("CERTIFICATE", &r.own);
    let marked = |text: String| count(&files(|f| f.added_marked = vec![text.into_bytes()])).0;
    let purposes = |trusted: &[u8]| {
        let aux = wrap(der::SEQUENCE, &wrap(der::SEQUENCE, &wrap(der::OID, trusted)));
        pem("TRUSTED CERTIFICATE", &[&r.own[..], &aux].concat())
    };
    // Fuera de las carpetas de anclas hace falta decir que es de confianza.
    assert_eq!(marked(object(&format!("trusted: true\n{own}"))), 3);
    assert_eq!(marked(object(&own)), 2);
    assert_eq!(marked(object(&format!("trusted: false\n{own}"))), 2);
    assert_eq!(marked(own.clone()), 2);
    assert_eq!(marked(purposes(SERVER)), 3);
    assert_eq!(marked(purposes(CLIENT)), 2);
    // En ellas basta con estar, salvo que diga que no es para servidores.
    let anchored = |text: String| count(&files(|f| f.added = vec![text.into_bytes()])).0;
    assert_eq!(anchored(object(&own)), 3);
    assert_eq!(anchored(object(&format!("trusted: false\n{own}"))), 2);
    assert_eq!(anchored(purposes(CLIENT)), 2);
    // Una restriccion de usos de p11-kit sobre su clave, en atributo o en bloque.
    let restriction = |usage: &[u8], key_line: String| {
        let value = wrap(der::SEQUENCE, &[wrap(der::OID, EKU), wrap(der::OCTET_STRING, &wrap(der::SEQUENCE, &wrap(der::OID, usage)))].concat());
        object(&format!("class: x-certificate-extension\nobject-id: 2.5.29.37\nvalue: \"{}\"\n{key_line}", percent(&value)))
    };
    let spki = key(4).spki();
    for line in [format!("x-public-key-info: \"{}\"", percent(&spki)), pem("PUBLIC KEY", &spki)] {
        for (usage, anchors) in [(CLIENT, 2), (SERVER, 3)] {
            let f = files(|f| {
                f.added = vec![own.clone().into_bytes()];
                f.added_marked = vec![restriction(usage, line.clone()).into_bytes()];
            });
            assert_eq!(count(&f).0, anchors, "{line}");
        }
    }
}

#[test]
fn ficheros_hostiles_sin_panico() {
    let r = three();
    let text = [object(&format!("x-distrusted: true\nissuer: \"%zz\"\n{}", pem("CERTIFICATE", &r.one))), pem("TRUSTED CERTIFICATE", &r.own)].concat();
    for n in 0..text.len() {
        let _ = local::read(&text.as_bytes()[..n]);
        let mut bytes = text.clone().into_bytes();
        bytes[n] ^= 0x55;
        let _ = local::read(&bytes);
    }
    // Muchas entradas no cortan el fichero: la marca del final sigue contando.
    let many = object("class: data").repeat(20_000) + &object(&format!("x-distrusted: true\n{}", pem("CERTIFICATE", &r.one)));
    assert_eq!(world_under(&files(|f| f.marked = vec![many.into_bytes()])), Err(ChainError::Distrusted));
}

// ---------------------------------------------------------------- Certificate Transparency

const SCT_EXT: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0xd6, 0x79, 0x02, 0x04, 0x02];
const SCT_OCSP: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0xd6, 0x79, 0x02, 0x04, 0x05];

/// Registros de prueba (claves 5, 6, 7 y 3): A y B en servicio de operadores distintos, A2 otro del
/// primero y C retirado.
const A: usize = 5;
const B: usize = 6;
const A2: usize = 7;
const C: usize = 3;
const RETIRED_AT: i64 = NOW - 1000;

fn logs() -> CtLogs {
    let log = |k: usize, operator: &str, state| CtLog { spki: key(k).spki(), operator: operator.into(), state };
    CtLogs::new(vec![
        log(A, "a", LogState::Current),
        log(B, "b", LogState::Current),
        log(A2, "a", LogState::Current),
        log(C, "c", LogState::Retired(RETIRED_AT)),
    ])
    .unwrap()
}

fn millis(seconds: i64) -> u64 {
    seconds as u64 * 1000
}

/// Un SCT del registro `log` sobre `entry` (tipo 0: la hoja; 1: la precertificacion).
fn sct(log: usize, time: u64, kind: u16, entry: &[u8]) -> Vec<u8> {
    let signed = [&[0, 0][..], &time.to_be_bytes(), &kind.to_be_bytes(), entry, &[0, 0]].concat();
    let signature = key(log).sign(Alg::Ecdsa(HashKind::Sha256), &signed);
    let id = Sha256::digest(&key(log).spki());
    [&[0][..], &id, &time.to_be_bytes(), &[0, 0, 4, 3], &(signature.len() as u16).to_be_bytes(), &signature].concat()
}

fn sct_list(scts: &[Vec<u8>]) -> Vec<u8> {
    let sized = |d: &[u8]| [&(d.len() as u16).to_be_bytes()[..], d].concat();
    sized(&scts.iter().flat_map(|s| sized(s)).collect::<Vec<_>>())
}

fn vec24(d: &[u8]) -> Vec<u8> {
    [&(d.len() as u32).to_be_bytes()[1..], d].concat()
}

/// La cadena de `world` con una hoja de 153 dias (o de 365), y la entrada de precertificacion.
fn ct_world(long: bool) -> (World, Vec<u8>) {
    let mut w = world();
    if !long {
        w.leaf.not_before = "260401000000Z";
        w.leaf.not_after = "260901000000Z";
    }
    let before = w.leaf.der(key(1));
    let tbs = Certificate::parse(&before).unwrap().tbs.to_vec();
    let entry = [&Sha256::digest(&key(1).spki())[..], &vec24(&tbs)].concat();
    (w, entry)
}

fn anchored(root: &[u8]) -> TrustAnchors {
    let mut a = public(&[(root, None)]);
    a.set_ct_logs(logs());
    a
}

/// La hoja con esos SCT incrustados: (registro, instante).
fn embedded(long: bool, scts: &[(usize, u64)]) -> Result<(), ChainError> {
    let (mut w, entry) = ct_world(long);
    let list: Vec<_> = scts.iter().map(|&(log, time)| sct(log, time, 1, &entry)).collect();
    w.leaf.set(SCT_EXT, false, wrap(der::OCTET_STRING, &sct_list(&list)));
    let [root, inter, leaf] = w.certs();
    outcome(&anchored(&root), &[leaf, inter])
}

#[test]
fn sct_incrustados() {
    let t = millis(NOW - 5000);
    let no = Err(ChainError::CtRequired);
    assert_eq!(embedded(false, &[(A, t), (B, t)]), Ok(()));
    assert_eq!(embedded(false, &[]), no);
    assert_eq!(embedded(false, &[(A, t)]), no);
    assert_eq!(embedded(false, &[(A, t), (A, t + 1)]), no);
    // Dos registros del mismo operador.
    assert_eq!(embedded(false, &[(A, t), (A2, t)]), no);
    // Mas de 180 dias: tres registros.
    assert_eq!(embedded(true, &[(A, t), (B, t)]), no);
    assert_eq!(embedded(true, &[(A, t), (B, t), (A2, t)]), Ok(()));
    // Un retirado cuenta si el SCT es anterior a su retirada y queda alguno en servicio.
    assert_eq!(embedded(false, &[(A, t), (C, millis(RETIRED_AT - 1))]), Ok(()));
    assert_eq!(embedded(false, &[(A, t), (C, millis(RETIRED_AT))]), no);
    assert_eq!(embedded(false, &[(C, t), (C, t + 1)]), no);
    // De un registro que no esta en la lista, o fechado en el futuro.
    assert_eq!(embedded(false, &[(A, t), (4, t)]), no);
    assert_eq!(embedded(false, &[(A, t), (B, millis(NOW + 1))]), no);
    // Sin la extension.
    let (w, _) = ct_world(false);
    let [root, inter, leaf] = w.certs();
    assert_eq!(outcome(&anchored(&root), &[leaf, inter]), no);
}

#[test]
fn sct_incrustados_con_la_firma_de_otra_cosa() {
    let t = millis(NOW - 5000);
    let (w, entry) = ct_world(false);
    let good = sct(B, t, 1, &entry);
    let mut broken = sct(A, t, 1, &entry);
    *broken.last_mut().unwrap() ^= 1;
    // Otro emisor (su clave va resumida en lo firmado) y como si fuera la hoja final.
    let other_issuer = [&Sha256::digest(&key(2).spki())[..], &entry[32..]].concat();
    for bad in [broken, sct(A, t, 1, &other_issuer), sct(A, t, 0, &entry)] {
        let mut w = w.clone();
        w.leaf.set(SCT_EXT, false, wrap(der::OCTET_STRING, &sct_list(&[bad, good.clone()])));
        let [root, inter, leaf] = w.certs();
        assert_eq!(outcome(&anchored(&root), &[leaf, inter]), Err(ChainError::CtRequired));
    }
}

/// Las hojas sin SCT incrustados, con las listas que llegan por TLS o por OCSP.
fn presented(tls: &[usize], stapled_logs: &[usize]) -> Result<(), ChainError> {
    let (w, _) = ct_world(false);
    let [root, inter, leaf] = w.certs();
    let entry = vec24(&leaf);
    let list = |logs: &[usize]| sct_list(&logs.iter().map(|&l| sct(l, millis(NOW - 5000), 0, &entry)).collect::<Vec<_>>());
    let ext = [wrap(der::OID, SCT_OCSP), wrap(der::OCTET_STRING, &wrap(der::OCTET_STRING, &list(stapled_logs)))].concat();
    let response = Answer { extensions: wrap(der::SEQUENCE, &wrap(der::SEQUENCE, &ext)), ..answer(GOOD) }.der(key(1));
    let scts = list(tls);
    let request =
        Request { server_name: HOST, now: NOW, ocsp: (!stapled_logs.is_empty()).then_some(&response[..]), scts: (!tls.is_empty()).then_some(&scts[..]) };
    verify_server(&anchored(&root), &[leaf, inter], request).map(|_| ())
}

#[test]
fn sct_por_tls_y_por_ocsp() {
    let no = Err(ChainError::CtRequired);
    for (tls, ocsp) in [(&[A, B][..], &[][..]), (&[], &[A, B]), (&[A], &[B])] {
        assert_eq!(presented(tls, ocsp), Ok(()), "{tls:?} {ocsp:?}");
    }
    // Uno solo, del mismo operador o con un retirado: no bastan.
    for (tls, ocsp) in [(&[A][..], &[][..]), (&[], &[B]), (&[A], &[A2]), (&[A, C], &[]), (&[], &[])] {
        assert_eq!(presented(tls, ocsp), no, "{tls:?} {ocsp:?}");
    }
}

#[test]
fn sin_lista_o_sin_ancla_publica_no_se_exige() {
    let (w, _) = ct_world(false);
    let [root, inter, leaf] = w.certs();
    let sent = [leaf, inter];
    assert_eq!(outcome(&public(&[(&root, None)]), &sent), Ok(()));
    let mut own = anchors(std::slice::from_ref(&root));
    own.set_ct_logs(logs());
    assert!(own.has_ct_logs());
    assert_eq!(outcome(&own, &sent), Ok(()));
}

#[test]
fn listas_de_sct_y_de_registros_hostiles() {
    let (w, _) = ct_world(false);
    let [root, inter, leaf] = w.certs();
    let entry = vec24(&leaf);
    let good = sct_list(&[sct(A, millis(NOW - 5000), 0, &entry), sct(B, millis(NOW - 5000), 0, &entry)]);
    let trusted = anchored(&root);
    let sent = [leaf, inter];
    let run = |list: &[u8]| verify_server(&trusted, &sent, Request { server_name: HOST, now: NOW, ocsp: None, scts: Some(list) }).map(|_| ());
    assert_eq!(run(&good), Ok(()));
    for n in 0..good.len() {
        assert_eq!(run(&good[..n]), Err(ChainError::CtRequired), "{n}");
        let mut bytes = good.clone();
        bytes[n] ^= 0x41;
        let _ = run(&bytes);
    }
    // Mas entradas que el tope: las de detras no se miran.
    let junk = vec![vec![1u8]; crate::x509::ct::MAX_SCTS];
    let buried = [junk, vec![sct(A, millis(NOW - 5000), 0, &entry), sct(B, millis(NOW - 5000), 0, &entry)]].concat();
    assert_eq!(run(&sct_list(&buried)), Err(ChainError::CtRequired));

    let log = |spki: Vec<u8>| CtLog { spki, operator: "a".into(), state: LogState::Current };
    assert!(CtLogs::new(Vec::new()).is_none());
    assert!(CtLogs::new(vec![log(key(A).spki()), log(vec![0x30, 0])]).is_none());
    assert!(CtLogs::new(vec![log(Key::ec(Curve::P384).spki())]).is_none());
    assert!(CtLogs::new(vec![log(key(A).spki()); crate::x509::ct::MAX_LOGS + 1]).is_none());
}
