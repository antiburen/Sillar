//! Respuesta OCSP grapada (RFC 6960 y 6066). Solo se mira la que acompana al handshake: no hay
//! consultas de revocacion en linea.

use super::chain::{CertKey, signature_alg_of};
use super::{Certificate, hash_of_oid, read_time};
use crate::der::{self, Reader};
use crate::prim::Sha1;

/// `id-pkix-ocsp-basic` (1.3.6.1.5.5.7.48.1.1).
const OID_BASIC: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x01];
/// `id-kp-OCSPSigning` (1.3.6.1.5.5.7.3.9).
const OID_KP_OCSP: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x09];
const OID_SHA1: &[u8] = &[0x2b, 0x0e, 0x03, 0x02, 0x1a];
/// Lista de SCT en una `singleExtensions` (1.3.6.1.4.1.11129.2.4.5, RFC 6962, 3.3).
const OID_SCT: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0xd6, 0x79, 0x02, 0x04, 0x05];
/// Certificados de respondedor delegado que se miran.
const MAX_RESPONDERS: usize = 4;

/// Lo que dice del certificado una respuesta firmada por su emisor (o por un delegado suyo).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    /// Vigente y sin revocar.
    Good,
    /// Revocado: vale aunque la respuesta haya vencido.
    Revoked,
    /// No hay respuesta que valga: ni confirma ni revoca.
    NoAnswer,
}

/// Estado de `leaf`, emitido por `issuer`, segun `response` (un `OCSPResponse`) en `now`.
pub(super) fn check(response: &[u8], leaf: &Certificate<'_>, issuer: &Certificate<'_>, now: i64) -> Status {
    read(response, leaf, issuer, now).unwrap_or(Status::NoAnswer)
}

/// Las partes de un `BasicOCSPResponse`.
struct Basic<'a> {
    /// `ResponseData` sin su cabecera, y entero (lo firmado).
    data_body: &'a [u8],
    data: &'a [u8],
    alg: &'a [u8],
    signature: &'a [u8],
    certs: Option<&'a [u8]>,
}

fn basic_response(response: &[u8]) -> Option<Basic<'_>> {
    let mut r = Reader::new(der::single(response, der::SEQUENCE)?);
    // responseStatus: successful.
    if r.expect(0x0A)? != [0] {
        return None;
    }
    let mut bytes = Reader::new(Reader::new(r.expect(der::CTX0)?).expect(der::SEQUENCE)?);
    if bytes.expect(der::OID)? != OID_BASIC {
        return None;
    }
    let mut basic = Reader::new(der::single(bytes.expect(der::OCTET_STRING)?, der::SEQUENCE)?);
    let before = basic.remaining();
    let data_body = basic.expect(der::SEQUENCE)?;
    let data = &before[..before.len() - basic.remaining().len()];
    let alg = basic.expect(der::SEQUENCE)?;
    let signature = basic.bits()?;
    let certs = basic.optional(der::CTX0)?;
    Some(Basic { data_body, data, alg, signature, certs })
}

/// La lista de SCT que la respuesta trae para `leaf`. No hace falta su firma: cada SCT va firmado
/// por su registro sobre la hoja entera.
pub(super) fn sct_list<'a>(response: &'a [u8], leaf: &Certificate<'_>, issuer: &Certificate<'_>) -> Option<&'a [u8]> {
    let (_, extensions) = single_status(basic_response(response)?.data_body, leaf, issuer, 0)?;
    let mut list = Reader::new(der::single(extensions?, der::SEQUENCE)?);
    while !list.is_empty() {
        let mut ext = Reader::new(list.expect(der::SEQUENCE)?);
        let oid = ext.expect(der::OID)?;
        ext.optional(0x01)?; // critical
        let value = ext.expect(der::OCTET_STRING)?;
        if oid == OID_SCT {
            return der::single(value, der::OCTET_STRING);
        }
    }
    None
}

fn read(response: &[u8], leaf: &Certificate<'_>, issuer: &Certificate<'_>, now: i64) -> Option<Status> {
    let Basic { data_body, data, alg, signature, certs } = basic_response(response)?;

    let (status, _) = single_status(data_body, leaf, issuer, now)?;
    let alg = signature_alg_of(alg)?;
    let signed_by = |spki: &[u8]| CertKey::from_spki(spki).is_some_and(|k| k.verify(alg, data, signature));
    if signed_by(issuer.spki) {
        return Some(status);
    }
    // Respondedor delegado: certificado del mismo emisor, vigente y con `OCSPSigning` expreso.
    let mut list = Reader::new(Reader::new(certs?).expect(der::SEQUENCE)?);
    let issuer_key = CertKey::from_spki(issuer.spki)?;
    for _ in 0..MAX_RESPONDERS {
        let before = list.remaining();
        list.expect(der::SEQUENCE)?;
        let Ok(c) = Certificate::parse(&before[..before.len() - list.remaining().len()]) else { continue };
        let delegated = c.issuer == issuer.subject
            && c.extensions.eku.as_ref().is_some_and(|e| e.contains(&OID_KP_OCSP))
            && !c.extensions.unknown_critical
            && c.not_before <= now
            && now <= c.not_after
            && signature_alg_of(c.signature_alg_der).is_some_and(|a| issuer_key.verify(a, c.tbs, c.signature));
        if delegated && signed_by(c.spki) {
            return Some(status);
        }
    }
    None
}

/// El estado que da `ResponseData` para `leaf`, todavia sin comprobar la firma, y las
/// `singleExtensions` de su entrada.
fn single_status<'a>(data: &'a [u8], leaf: &Certificate<'_>, issuer: &Certificate<'_>, now: i64) -> Option<(Status, Option<&'a [u8]>)> {
    let mut r = Reader::new(data);
    r.optional(der::CTX0)?; // version
    let (responder, _) = r.read()?;
    if responder != der::CTX1 && responder != 0xA2 {
        return None;
    }
    read_time(&mut r)?; // producedAt
    let mut responses = Reader::new(r.expect(der::SEQUENCE)?);

    let mut spki = Reader::new(der::single(issuer.spki, der::SEQUENCE)?);
    spki.expect(der::SEQUENCE)?;
    let key = spki.bits()?;

    let mut answer = None;
    while !responses.is_empty() {
        let mut single = Reader::new(responses.expect(der::SEQUENCE)?);
        let mut id = Reader::new(single.expect(der::SEQUENCE)?);
        let oid = Reader::new(id.expect(der::SEQUENCE)?).expect(der::OID)?;
        // El `CertID` puede resumirse con SHA-1 o con SHA-2: con otro resumen no se sabe de quien habla.
        let digest = |d: &[u8]| if oid == OID_SHA1 { Some(Sha1::digest(d).to_vec()) } else { hash_of_oid(oid).map(|h| h.digest(d)) };
        let name_hash = id.expect(der::OCTET_STRING)?;
        let key_hash = id.expect(der::OCTET_STRING)?;
        let serial = id.expect(der::INTEGER)?;
        let (status, info) = single.read()?;
        if serial != leaf.serial || digest(leaf.issuer).as_deref() != Some(name_hash) || digest(key).as_deref() != Some(key_hash) {
            continue;
        }
        let this_update = read_time(&mut single)?;
        let next_update = match single.optional(der::CTX0)? {
            Some(t) => Some(read_time(&mut Reader::new(t))?),
            None => None,
        };
        // `singleExtensions`: si esta mal formada, la entrada sigue valiendo sin ella.
        let extensions = single.optional(der::CTX1).flatten();
        let status = match status {
            0xA1 if !info.is_empty() => return Some((Status::Revoked, extensions)),
            0x80 if info.is_empty() && this_update <= now && next_update.is_some_and(|n| now <= n) => Status::Good,
            _ => Status::NoAnswer,
        };
        answer = Some((status, extensions));
    }
    answer
}
