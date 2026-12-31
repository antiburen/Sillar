//! Construccion y validacion de la cadena de un servidor TLS (RFC 5280, 6; RFC 6125 y 9525), para
//! los sistemas sin validador propio. Lo que envia el servidor es hostil: los certificados, los pasos
//! de la busqueda, las firmas y las comparaciones de nombres tienen tope.
//!
//! Se prueban todos los caminos de la hoja a un ancla (cadenas cruzadas, desordenadas y con
//! intermedios de sobra) hasta dar con uno que cumpla todas las reglas. Las anclas tambien las
//! cumplen (fechas, `basicConstraints`, usos, restricciones, clave); su firma no se mira. No se pide
//! ningun emisor por la red.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use sillar_sys::crypto::Curve;

use super::constraints::{Constraints, Violation};
use super::ct::{self, CtLogs};
use super::policy::{self, LeafError, MIN_RSA_BITS};
use super::{Certificate, KU_KEY_CERT_SIGN, MAX_CERT, OID_ANY_EKU, OID_KP_SERVER_AUTH, ocsp};
use crate::der::{self, Reader};
use crate::prim::sig::{self, PublicKey, SigAlg, ecdsa_scalars};
use crate::{fachada, pkix};

/// Certificados que puede enviar el servidor.
pub const MAX_SENT: usize = 16;
/// Intermedios de un camino, sin contar la hoja ni el ancla.
pub const MAX_INTERMEDIATES: usize = 8;
/// Firmas que se comprueban como mucho por cadena.
pub const MAX_SIGNATURES: u32 = 32;
/// Emisores candidatos que se miran como mucho por cadena.
const MAX_STEPS: u32 = 256;
/// Comparaciones de nombres contra restricciones por cadena.
const MAX_NAME_CHECKS: u32 = 1 << 16;
/// Anclas que se cargan como mucho.
pub const MAX_ANCHORS: usize = 2000;

/// `id-Ed25519` (1.3.101.112).
const OID_ED25519: &[u8] = &[0x2b, 0x65, 0x70];
const OID_P521: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x23];

/// Por que no se acepta la cadena.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainError {
    /// La hoja no se lee, o lo enviado pasa de los topes.
    Malformed,
    /// Ningun camino llega a un ancla.
    UnknownAuthority,
    NameMismatch,
    Expired,
    NotYetValid,
    Revoked,
    /// La hoja exige la respuesta OCSP grapada ("must-staple") y no vino una que confirme que vale.
    MissingStaple,
    /// Una hoja de CA publica valida durante mas de lo que permite el CA/B Forum.
    ValidityTooLong,
    /// Algun certificado del camino esta marcado como no fiable.
    Distrusted,
    /// La hoja se emitio despues de la fecha desde la que ya no se confia en lo que emite su ancla.
    DistrustedAfter,
    /// Hoja de CA publica sin los SCT que exige Certificate Transparency (con lista de registros).
    CtRequired,
    /// Firma con un algoritmo que no se admite (MD5, SHA-1, ...).
    WeakSignature,
    /// Clave corta o de un tipo que no se admite.
    WeakKey,
    NameConstraints,
    /// Emisor que no es CA, hoja que lo es, o `pathLenConstraint` incumplido.
    BasicConstraints,
    KeyUsage,
    ExtendedKeyUsage,
    CriticalExtension,
    /// Un campo o extension que no cumple RFC 5280.
    Invalid,
    /// La cadena pide mas trabajo del permitido.
    TooComplex,
}

/// Cadena aceptada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    /// El camino validado en DER, de la hoja al ancla.
    pub chain: Vec<Vec<u8>>,
    /// Hubo una respuesta OCSP grapada que confirma que la hoja no esta revocada.
    pub revocation_checked: bool,
}

/// Las raices de confianza y lo que se sabe de ellas. Las publicas (las de la lista de Mozilla)
/// obligan a las reglas de las CA publicas: vida maxima, fecha de desconfianza y, si hay lista de
/// registros, Certificate Transparency. Las demas (las del administrador) quedan fuera de ellas.
#[derive(Default)]
pub struct TrustAnchors {
    certs: Vec<Anchor>,
    by_subject: HashMap<Vec<u8>, Vec<usize>>,
    /// `SubjectPublicKeyInfo` que no valen en ningun sitio de un camino.
    distrusted_keys: HashSet<Vec<u8>>,
    /// Numeros de serie que no valen, por emisor.
    distrusted_serials: HashMap<Vec<u8>, HashSet<Vec<u8>>>,
    /// `nameConstraints` que se imponen a las autoridades con esa clave, ademas de las suyas.
    pub(super) imposed_names: HashMap<Vec<u8>, &'static [u8]>,
    ct_logs: Option<CtLogs>,
    /// Algo que quitaba confianza no se ha podido leer.
    unreadable: bool,
}

struct Anchor {
    /// Las de la lista propia apuntan a los datos del ejecutable, sin copia.
    der: Cow<'static, [u8]>,
    public: bool,
    /// Segundos Unix: las hojas con `notBefore` posterior no valen por esta ancla.
    distrust_after: Option<i64>,
}

impl TrustAnchors {
    pub fn new() -> TrustAnchors {
        TrustAnchors::default()
    }

    /// Las de un fichero PEM con bloques `CERTIFICATE`, como las de [`TrustAnchors::add`]. Lo que no
    /// sea uno legible se salta.
    pub fn from_pem(pem: &[u8]) -> TrustAnchors {
        let mut anchors = TrustAnchors::new();
        let mut block: Option<Vec<u8>> = None;
        for line in pem.split(|&b| b == b'\n') {
            let line = line.trim_ascii();
            if line == b"-----BEGIN CERTIFICATE-----" {
                block = Some(Vec::new());
            } else if line == b"-----END CERTIFICATE-----" {
                if let Some(der) = block.take().and_then(|b| sillar_url::data::base64(&b)) {
                    anchors.add(der);
                }
            } else if let Some(b) = &mut block {
                b.extend_from_slice(line);
                if b.len() > 2 * MAX_CERT {
                    block = None;
                }
            }
        }
        anchors
    }

    /// Anade un ancla que no es de una CA publica (instalada por el administrador, o de prueba).
    /// `false` si no se lee, ya estaba o no caben mas.
    pub fn add(&mut self, der: Vec<u8>) -> bool {
        self.insert(Anchor { der: Cow::Owned(der), public: false, distrust_after: None })
    }

    /// Anade un ancla de CA publica, con su fecha de desconfianza si la tiene.
    pub fn add_public(&mut self, der: Cow<'static, [u8]>, distrust_after: Option<i64>) -> bool {
        self.insert(Anchor { der, public: true, distrust_after })
    }

    fn insert(&mut self, anchor: Anchor) -> bool {
        let Ok(c) = Certificate::parse(&anchor.der) else { return false };
        if self.certs.len() >= MAX_ANCHORS {
            return false;
        }
        let list = self.by_subject.entry(c.subject.to_vec()).or_default();
        if list.iter().any(|&i| self.certs[i].der == anchor.der) {
            return false;
        }
        list.push(self.certs.len());
        self.certs.push(anchor);
        true
    }

    /// Ningun certificado con esa clave (`SubjectPublicKeyInfo` DER) vale, este donde este.
    pub fn distrust_key(&mut self, spki: &[u8]) {
        self.distrusted_keys.insert(spki.to_vec());
    }

    /// No vale el certificado de ese emisor (`Name` DER) con ese numero de serie.
    pub fn distrust_serial(&mut self, issuer: &[u8], serial: &[u8]) {
        self.distrusted_serials.entry(issuer.to_vec()).or_default().insert(serial.to_vec());
    }

    /// Lo que cuelgue de una autoridad con esa clave ha de cumplir ademas `constraints` (el valor DER de
    /// una extension `nameConstraints`).
    pub fn impose_names(&mut self, spki: &[u8], constraints: &'static [u8]) {
        self.imposed_names.insert(spki.to_vec(), constraints);
    }

    pub(super) fn mark_unreadable(&mut self) {
        self.unreadable = true;
    }

    /// Algo que quitaba confianza no se ha podido leer: con estas anclas no se debe conectar.
    pub fn is_unreadable(&self) -> bool {
        self.unreadable
    }

    fn is_distrusted(&self, c: &Certificate<'_>) -> bool {
        self.distrusted_keys.contains(c.spki) || self.distrusted_serials.get(c.issuer).is_some_and(|s| s.contains(c.serial))
    }

    /// Registros de Certificate Transparency. Sin ellos no se exige ningun SCT.
    pub fn set_ct_logs(&mut self, logs: CtLogs) {
        self.ct_logs = Some(logs);
    }

    /// Hay registros: conviene pedir los SCT al servidor.
    pub fn has_ct_logs(&self) -> bool {
        self.ct_logs.is_some()
    }

    /// Cuantas son de CA publicas.
    pub fn public_len(&self) -> usize {
        self.certs.iter().filter(|a| a.public).count()
    }

    pub fn len(&self) -> usize {
        self.certs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.certs.is_empty()
    }

    fn named<'a>(&'a self, subject: &[u8]) -> impl Iterator<Item = &'a Anchor> {
        self.by_subject.get(subject).into_iter().flatten().map(|&i| &self.certs[i])
    }
}

/// Algoritmo de la firma de un certificado o de una respuesta OCSP.
#[derive(Clone, Copy, Debug)]
pub(super) enum CertAlg {
    Tls(SigAlg),
    Ed25519,
}

/// El de un `AlgorithmIdentifier` (su contenido). `None` si no se admite.
pub(super) fn signature_alg_of(body: &[u8]) -> Option<CertAlg> {
    let mut r = Reader::new(body);
    if r.expect(der::OID)? == OID_ED25519 {
        return r.is_empty().then_some(CertAlg::Ed25519);
    }
    super::parse_sig_alg(body).map(CertAlg::Tls)
}

/// Clave de un certificado de la cadena: las de TLS y ademas P-521 y Ed25519.
pub(super) enum CertKey {
    Tls(PublicKey),
    P521 { x: Vec<u8>, y: Vec<u8> },
    Ed25519([u8; 32]),
}

impl CertKey {
    /// `None` si el tipo no se admite o si es RSA de menos de [`MIN_RSA_BITS`] bits.
    pub(super) fn from_spki(spki: &[u8]) -> Option<CertKey> {
        if let Some(k) = PublicKey::from_spki(spki) {
            let short = matches!(k, PublicKey::Rsa { .. }) && k.bits() < MIN_RSA_BITS;
            return (!short).then_some(CertKey::Tls(k));
        }
        let (oid, params, key) = pkix::parse_spki(spki).ok()?;
        if oid == OID_ED25519 {
            return params.is_none().then(|| key.try_into().ok().map(CertKey::Ed25519))?;
        }
        if oid == pkix::OID_EC && params == Some((der::OID, OID_P521)) && key.len() == 133 && key[0] == 4 {
            let (x, y) = key[1..].split_at(66);
            return fachada::ec_public_valid(Curve::P521, x, y).then(|| CertKey::P521 { x: x.to_vec(), y: y.to_vec() });
        }
        None
    }

    pub(super) fn verify(&self, alg: CertAlg, msg: &[u8], signature: &[u8]) -> bool {
        match (self, alg) {
            (CertKey::Tls(k), CertAlg::Tls(a)) => sig::verify(k, a, msg, signature),
            (CertKey::P521 { x, y }, CertAlg::Tls(SigAlg::Ecdsa(h))) => {
                let Some(raw) = ecdsa_scalars(66, signature) else { return false };
                fachada::ecdsa_verify(Curve::P521, x, y, &h.digest(msg), &raw).unwrap_or(false)
            }
            (CertKey::Ed25519(k), CertAlg::Ed25519) => signature.try_into().is_ok_and(|s| crate::ed25519::verify(k, msg, s)),
            _ => false,
        }
    }
}

/// Lo que se pide comprobar.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    /// Nombre ASCII o IP literal sin corchetes al que se conecto.
    pub server_name: &'a str,
    /// Segundos Unix.
    pub now: i64,
    /// `OCSPResponse` grapado a la hoja, si vino. Quien valida pide siempre el grapado: una hoja que
    /// lo exige se rechaza sin el.
    pub ocsp: Option<&'a [u8]>,
    /// `SignedCertificateTimestampList` de la extension de TLS (RFC 6962, 3.3), si vino.
    pub scts: Option<&'a [u8]>,
}

/// Valida lo que envio el servidor (`sent`: la hoja primero; el resto, intermedios posibles en
/// cualquier orden) contra `anchors`.
pub fn verify_server(anchors: &TrustAnchors, sent: &[Vec<u8>], request: Request<'_>) -> Result<Verified, ChainError> {
    let Some(leaf) = sent.first() else { return Err(ChainError::Malformed) };
    if sent.len() > MAX_SENT || sent.iter().any(|c| c.len() > MAX_CERT) {
        return Err(ChainError::Malformed);
    }
    let leaf = Certificate::parse(leaf).map_err(|_| ChainError::Malformed)?;
    // Los que no se leen o estan repetidos no sirven de emisor.
    let mut pool: Vec<Certificate<'_>> = Vec::new();
    for der in &sent[1..] {
        if let Ok(c) = Certificate::parse(der)
            && !pool.iter().any(|p| p.der == c.der)
        {
            pool.push(c);
        }
    }
    let mut search = Search {
        anchors,
        pool: &pool,
        request,
        steps: MAX_STEPS,
        signatures: MAX_SIGNATURES,
        name_checks: MAX_NAME_CHECKS,
        seen: HashMap::new(),
        transparency: HashMap::new(),
        best: (0, ChainError::UnknownAuthority),
    };
    match search.extend(&mut vec![leaf]) {
        Ok(Some(v)) => Ok(v),
        Ok(None) => Err(search.best.1),
        Err(fatal) => Err(fatal),
    }
}

struct Search<'s, 'c> {
    anchors: &'c TrustAnchors,
    pool: &'s [Certificate<'c>],
    request: Request<'s>,
    steps: u32,
    signatures: u32,
    name_checks: u32,
    /// Firmas ya comprobadas: (certificado, clave del emisor).
    seen: HashMap<(&'c [u8], &'c [u8]), bool>,
    /// Si los SCT bastan, por clave del emisor de la hoja (lo demas no cambia entre caminos).
    transparency: HashMap<&'c [u8], bool>,
    /// El error que se daria: el del camino que mas cerca quedo.
    best: (u8, ChainError),
}

impl<'c> Search<'_, 'c> {
    fn note(&mut self, rank: u8, error: ChainError) {
        if rank > self.best.0 {
            self.best = (rank, error);
        }
    }

    /// Alarga el camino por todos sus emisores posibles, primero las anclas.
    fn extend(&mut self, path: &mut Vec<Certificate<'c>>) -> Result<Option<Verified>, ChainError> {
        let Some(last) = path.last().cloned() else { return Ok(None) };
        let anchors = self.anchors;
        for trusted in anchors.named(last.issuer) {
            let Ok(anchor) = Certificate::parse(&trusted.der) else { continue };
            if !self.signed(&last, &anchor)? {
                continue;
            }
            path.push(anchor);
            let result = self.validate(path, trusted);
            let verified = match result {
                Ok(()) => Some(self.revocation(path)?),
                Err(e @ ChainError::TooComplex) => return Err(e),
                Err(e) => {
                    let rank = match e {
                        // Se miran al final: el camino cumple todo lo demas.
                        ChainError::DistrustedAfter | ChainError::CtRequired => 5,
                        ChainError::Expired | ChainError::NotYetValid => 4,
                        ChainError::NameMismatch => 3,
                        _ => 2,
                    };
                    self.note(rank, e);
                    None
                }
            };
            path.pop();
            if verified.is_some() {
                return Ok(verified);
            }
        }
        if path.len() > MAX_INTERMEDIATES {
            return Ok(None);
        }
        let pool = self.pool;
        for c in pool.iter().filter(|c| c.subject == last.issuer) {
            // Ni ciclos ni la misma CA dos veces.
            if path.iter().any(|p| p.subject == c.subject && p.spki == c.spki) || !self.signed(&last, c)? {
                continue;
            }
            path.push(c.clone());
            let found = self.extend(path)?;
            path.pop();
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    /// La firma de `child` es de `issuer`.
    fn signed(&mut self, child: &Certificate<'c>, issuer: &Certificate<'c>) -> Result<bool, ChainError> {
        self.steps = self.steps.checked_sub(1).ok_or(ChainError::TooComplex)?;
        if let Some(&ok) = self.seen.get(&(child.der, issuer.spki)) {
            return Ok(ok);
        }
        let Some(alg) = signature_alg_of(child.signature_alg_der) else {
            self.note(1, ChainError::WeakSignature);
            return Ok(false);
        };
        let Some(key) = CertKey::from_spki(issuer.spki) else {
            self.note(1, ChainError::WeakKey);
            return Ok(false);
        };
        self.signatures = self.signatures.checked_sub(1).ok_or(ChainError::TooComplex)?;
        let ok = key.verify(alg, child.tbs, child.signature);
        self.seen.insert((child.der, issuer.spki), ok);
        Ok(ok)
    }

    /// Todas las reglas sobre un camino completo (la hoja primero, el ancla al final) cuyas firmas ya
    /// se comprobaron.
    fn validate(&mut self, path: &[Certificate<'c>], anchor: &Anchor) -> Result<(), ChainError> {
        if path.iter().any(|c| self.anchors.is_distrusted(c)) {
            return Err(ChainError::Distrusted);
        }
        let top = path.len() - 1;
        for (i, c) in path.iter().enumerate() {
            let ext = &c.extensions;
            if ext.unknown_critical || ext.policy_constraints {
                return Err(ChainError::CriticalExtension);
            }
            if CertKey::from_spki(c.spki).is_none() {
                return Err(ChainError::WeakKey);
            }
            if i < top && (!positive_serial(c.serial) || !ext.authority_info.is_none_or(well_formed_access)) {
                return Err(ChainError::Invalid);
            }
            if i == 0 {
                continue;
            }
            // Los emisores, ancla incluida.
            if empty_name(c.subject) {
                return Err(ChainError::Invalid);
            }
            let Some((true, path_len)) = ext.basic_constraints else { return Err(ChainError::BasicConstraints) };
            // Solo cuentan los intermedios de debajo que no se emiten a si mismos.
            let below = path[1..i].iter().filter(|c| c.issuer != c.subject).count();
            if path_len.is_some_and(|max| below > max as usize) {
                return Err(ChainError::BasicConstraints);
            }
            if ext.key_usage.is_some_and(|ku| ku & KU_KEY_CERT_SIGN == 0) {
                return Err(ChainError::KeyUsage);
            }
            if ext.eku.as_ref().is_some_and(|e| !e.contains(&OID_KP_SERVER_AUTH) && !e.contains(&OID_ANY_EKU)) {
                return Err(ChainError::ExtendedKeyUsage);
            }
            for value in ext.name_constraints.into_iter().chain(self.anchors.imposed_names.get(c.spki).copied()) {
                let constraints = Constraints::parse(value).ok_or(ChainError::NameConstraints)?;
                for (j, below) in path[..i].iter().enumerate() {
                    // RFC 5280, 6.1.3: un intermedio emitido a si mismo queda fuera; la hoja, nunca.
                    if j > 0 && below.issuer == below.subject {
                        continue;
                    }
                    constraints.check(below, &mut self.name_checks).map_err(|v| match v {
                        Violation::Names => ChainError::NameConstraints,
                        Violation::TooComplex => ChainError::TooComplex,
                    })?;
                }
            }
        }

        let leaf = &path[0];
        let ext = &leaf.extensions;
        if matches!(ext.basic_constraints, Some((true, _))) {
            return Err(ChainError::BasicConstraints);
        }
        if ext.key_usage.is_some_and(|ku| ku & KU_KEY_CERT_SIGN != 0) {
            return Err(ChainError::KeyUsage);
        }
        if ext.name_constraints.is_some() || (empty_name(leaf.subject) && !ext.san.is_some_and(|(critical, _)| critical)) {
            return Err(ChainError::Invalid);
        }
        let Request { server_name, now, .. } = self.request;
        // Las mismas comprobaciones de la hoja que hace el camino de Windows.
        policy::check_leaf(leaf, server_name, now).map_err(|e| match e {
            LeafError::NameMismatch => ChainError::NameMismatch,
            LeafError::Expired => ChainError::Expired,
            LeafError::NotYetValid => ChainError::NotYetValid,
            LeafError::ValidityTooLong => ChainError::ValidityTooLong,
            LeafError::NotForServerAuth => ChainError::ExtendedKeyUsage,
            LeafError::KeyUsage => ChainError::KeyUsage,
            LeafError::UnknownCriticalExtension => ChainError::CriticalExtension,
            LeafError::WeakKey => ChainError::WeakKey,
        })?;
        for c in &path[1..] {
            match policy::check_dates(c, now) {
                Ok(()) => {}
                Err(LeafError::NotYetValid) => return Err(ChainError::NotYetValid),
                Err(_) => return Err(ChainError::Expired),
            }
        }
        // Lo que sigue solo obliga a las CA publicas: lo dice la lista, no la hoja.
        if !anchor.public {
            return Ok(());
        }
        if policy::validity_too_long(leaf) {
            return Err(ChainError::ValidityTooLong);
        }
        // Como Mozilla (`CKA_NSS_SERVER_DISTRUST_AFTER`): cuenta el `notBefore` de la hoja.
        if anchor.distrust_after.is_some_and(|after| leaf.not_before > after) {
            return Err(ChainError::DistrustedAfter);
        }
        self.transparent(path)
    }

    /// Certificate Transparency de la hoja, si hay lista de registros.
    fn transparent(&mut self, path: &[Certificate<'c>]) -> Result<(), ChainError> {
        let (Some(logs), [leaf, issuer, ..]) = (&self.anchors.ct_logs, path) else { return Ok(()) };
        let Request { ocsp, scts, now, .. } = self.request;
        let ok = *self.transparency.entry(issuer.spki).or_insert_with(|| {
            let stapled = ocsp.and_then(|r| ocsp::sct_list(r, leaf, issuer));
            ct::compliant(logs, leaf, issuer, &[scts, stapled], now)
        });
        if ok { Ok(()) } else { Err(ChainError::CtRequired) }
    }

    /// El resultado de un camino valido: se rechaza si la respuesta grapada dice que la hoja esta
    /// revocada, o si la hoja la exige y no hay una buena.
    fn revocation(&self, path: &[Certificate<'c>]) -> Result<Verified, ChainError> {
        let status = match (self.request.ocsp, path) {
            (Some(response), [leaf, issuer, ..]) => ocsp::check(response, leaf, issuer, self.request.now),
            _ => ocsp::Status::NoAnswer,
        };
        if status == ocsp::Status::Revoked {
            return Err(ChainError::Revoked);
        }
        // RFC 7633, 4.3.3: se pidio `status_request` y la hoja dice que el servidor lo cumple.
        if status != ocsp::Status::Good && path.first().is_some_and(|leaf| leaf.extensions.must_staple) {
            return Err(ChainError::MissingStaple);
        }
        Ok(Verified { chain: path.iter().map(|c| c.der.to_vec()).collect(), revocation_checked: status == ocsp::Status::Good })
    }
}

/// `Name` sin ningun RDN.
fn empty_name(name: &[u8]) -> bool {
    der::single(name, der::SEQUENCE).is_some_and(<[u8]>::is_empty)
}

/// RFC 5280, 4.1.2.2: positivo y de como mucho 20 bytes.
fn positive_serial(serial: &[u8]) -> bool {
    serial.len() <= 20 && serial.first().is_some_and(|b| b & 0x80 == 0) && serial.iter().any(|&b| b != 0)
}

/// `AuthorityInfoAccessSyntax`: al menos un par de metodo y nombre.
fn well_formed_access(value: &[u8]) -> bool {
    let Some(list) = der::single(value, der::SEQUENCE).filter(|l| !l.is_empty()) else { return false };
    let mut r = Reader::new(list);
    while !r.is_empty() {
        let Some(item) = r.expect(der::SEQUENCE) else { return false };
        let mut i = Reader::new(item);
        // El nombre es un `GeneralName`: etiqueta de contexto.
        if i.expect(der::OID).is_none() || i.read().is_none_or(|(tag, _)| tag & 0xC0 != 0x80) || !i.is_empty() {
            return false;
        }
    }
    true
}
