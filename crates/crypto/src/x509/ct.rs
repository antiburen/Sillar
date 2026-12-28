//! Certificate Transparency (RFC 6962): los SCT incrustados en la hoja, los de la extension de TLS y
//! los de la respuesta OCSP, contra la lista de registros que de quien llama, con la politica publica
//! de Chrome. Aqui no hay ninguna lista: sin ella no se exige nada.
//!
//! Basta con una de las dos vias:
//! - Incrustados: alguno de un registro en servicio; 2 registros distintos (3 si la hoja vale mas de
//!   180 dias), contando los retirados solo para los SCT anteriores a su retirada; y 2 operadores.
//! - TLS y OCSP: 2 registros en servicio de 2 operadores.
//!
//! Un SCT solo cuenta si es de la version 1, de un registro de la lista, con fecha no posterior a la
//! actual y firma buena. Lo demas se ignora.

use std::collections::HashMap;

use super::Certificate;
use crate::der::{self, Reader};
use crate::prim::sha2::{HashKind, Sha256};
use crate::prim::sig::{self, PublicKey, SigAlg};

/// SCT que se miran como mucho por cada via.
pub const MAX_SCTS: usize = 16;
/// Registros que admite una lista.
pub const MAX_LOGS: usize = 512;
/// Vida de la hoja hasta la que bastan dos registros.
const SHORT_LIFETIME: i64 = 180 * 86_400;

const OID_EXT_SCT: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0xd6, 0x79, 0x02, 0x04, 0x02];
const X509_ENTRY: u16 = 0;
const PRECERT_ENTRY: u16 = 1;

/// Estado de un registro. Los pendientes y los rechazados no se ponen en la lista.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogState {
    /// En servicio: "qualified", "usable" o "readonly".
    Current,
    /// Retirado en ese instante (segundos Unix).
    Retired(i64),
}

/// Un registro de la lista.
#[derive(Clone, Debug)]
pub struct CtLog {
    /// `SubjectPublicKeyInfo` DER: ECDSA P-256 o RSA de 2048 bits o mas (RFC 6962, 2.1.4).
    pub spki: Vec<u8>,
    pub operator: String,
    pub state: LogState,
}

/// Los registros por su identificador (el SHA-256 de su clave).
pub struct CtLogs {
    by_id: HashMap<[u8; 32], (PublicKey, SigAlg, String, LogState)>,
}

impl CtLogs {
    /// `None` si la lista esta vacia, es demasiado larga o alguna clave no se admite: una lista a
    /// medias rechazaria sitios buenos sin decir por que.
    pub fn new(logs: Vec<CtLog>) -> Option<CtLogs> {
        if logs.is_empty() || logs.len() > MAX_LOGS {
            return None;
        }
        let mut by_id = HashMap::new();
        for log in logs {
            let key = PublicKey::from_spki(&log.spki)?;
            let alg = match &key {
                PublicKey::Rsa { .. } if key.bits() >= 2048 => SigAlg::RsaPkcs1(HashKind::Sha256),
                PublicKey::Ec { curve: crate::prim::EcCurve::P256, .. } => SigAlg::Ecdsa(HashKind::Sha256),
                _ => return None,
            };
            by_id.insert(Sha256::digest(&log.spki), (key, alg, log.operator, log.state));
        }
        Some(CtLogs { by_id })
    }
}

/// Un SCT de la version 1, sin comprobar.
struct Sct<'a> {
    id: [u8; 32],
    /// Milisegundos Unix.
    timestamp: u64,
    extensions: &'a [u8],
    /// Algoritmos de resumen y de firma de TLS 1.2.
    algorithm: [u8; 2],
    signature: &'a [u8],
}

fn take<'a>(data: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, tail) = data.split_at_checked(n)?;
    *data = tail;
    Some(head)
}

/// Vector de TLS con la longitud en dos bytes.
fn vec16<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
    let n = take(data, 2)?;
    take(data, usize::from(u16::from_be_bytes([n[0], n[1]])))
}

fn parse_sct(mut data: &[u8]) -> Option<Sct<'_>> {
    if take(&mut data, 1)? != [0] {
        return None;
    }
    let id = take(&mut data, 32)?.try_into().ok()?;
    let timestamp = u64::from_be_bytes(take(&mut data, 8)?.try_into().ok()?);
    let extensions = vec16(&mut data)?;
    let algorithm = take(&mut data, 2)?.try_into().ok()?;
    let signature = vec16(&mut data)?;
    data.is_empty().then_some(Sct { id, timestamp, extensions, algorithm, signature })
}

/// Los SCT legibles de una `SignedCertificateTimestampList` (RFC 6962, 3.3). Una lista mal formada
/// no tiene ninguno; un SCT de otra version o roto se salta.
fn parse_list(mut data: &[u8]) -> Vec<Sct<'_>> {
    let Some(mut list) = vec16(&mut data).filter(|_| data.is_empty()) else { return Vec::new() };
    let mut out = Vec::new();
    for _ in 0..MAX_SCTS {
        let Some(item) = vec16(&mut list) else { break };
        out.extend(parse_sct(item));
    }
    out
}

/// El `TBSCertificate` de la hoja sin la extension de los SCT: lo que firmo el registro antes de que
/// existieran (RFC 6962, 3.2).
fn precert_tbs(tbs: &[u8]) -> Option<Vec<u8>> {
    let mut fields = Reader::new(der::single(tbs, der::SEQUENCE)?);
    let mut out = Vec::with_capacity(tbs.len());
    while !fields.is_empty() {
        let before = fields.remaining();
        let (tag, body) = fields.read()?;
        if tag != 0xA3 {
            out.extend_from_slice(&before[..before.len() - fields.remaining().len()]);
            continue;
        }
        let mut list = Reader::new(der::single(body, der::SEQUENCE)?);
        let mut kept = Vec::new();
        while !list.is_empty() {
            let before = list.remaining();
            let ext = list.expect(der::SEQUENCE)?;
            if Reader::new(ext).expect(der::OID)? != OID_EXT_SCT {
                kept.extend_from_slice(&before[..before.len() - list.remaining().len()]);
            }
        }
        if !kept.is_empty() {
            der::tlv(0xA3, &der::wrap(der::SEQUENCE, &kept), &mut out);
        }
    }
    Some(der::wrap(der::SEQUENCE, &out))
}

/// Lo firmado por un registro: `entry` es la entrada (`ASN.1Cert` o `PreCert`) ya codificada.
fn signed_data(sct: &Sct<'_>, entry_type: u16, entry: &[u8]) -> Vec<u8> {
    // sct_version v1 y signature_type certificate_timestamp.
    let mut data = vec![0, 0];
    data.extend_from_slice(&sct.timestamp.to_be_bytes());
    data.extend_from_slice(&entry_type.to_be_bytes());
    data.extend_from_slice(entry);
    data.extend_from_slice(&(sct.extensions.len() as u16).to_be_bytes());
    data.extend_from_slice(sct.extensions);
    data
}

/// `opaque<1..2^24-1>`.
fn put_vec24(out: &mut Vec<u8>, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes()[1..]);
    out.extend_from_slice(data);
}

/// Registro, operador y estado de cada SCT bueno de la lista.
fn valid<'l>(logs: &'l CtLogs, list: &[u8], entry_type: u16, entry: &[u8], now: i64) -> Vec<([u8; 32], &'l str, LogState, u64)> {
    let mut out = Vec::new();
    for sct in parse_list(list) {
        let Some((key, alg, operator, state)) = logs.by_id.get(&sct.id) else { continue };
        // sha256 (4) con rsa (1) o ecdsa (3), segun la clave del registro.
        let expected = [4, if matches!(alg, SigAlg::Ecdsa(_)) { 3 } else { 1 }];
        let not_later = sct.timestamp / 1000 <= u64::try_from(now).unwrap_or(0);
        if sct.algorithm == expected && not_later && sig::verify(key, *alg, &signed_data(&sct, entry_type, entry), sct.signature) {
            out.push((sct.id, operator.as_str(), *state, sct.timestamp));
        }
    }
    out
}

/// Dos o mas distintos.
fn two_operators<'a>(mut operators: impl Iterator<Item = &'a str>) -> bool {
    operators.next().is_some_and(|first| operators.any(|o| o != first))
}

/// Si los SCT de `leaf` bastan. `presented`: las listas que llegaron fuera del certificado (TLS y
/// OCSP).
pub(super) fn compliant(logs: &CtLogs, leaf: &Certificate<'_>, issuer: &Certificate<'_>, presented: &[Option<&[u8]>], now: i64) -> bool {
    embedded(logs, leaf, issuer, now).unwrap_or(false) || delivered(logs, leaf, presented, now)
}

fn embedded(logs: &CtLogs, leaf: &Certificate<'_>, issuer: &Certificate<'_>, now: i64) -> Option<bool> {
    let list = der::single(leaf.extensions.sct_list?, der::OCTET_STRING)?;
    let mut entry = Sha256::digest(issuer.spki).to_vec();
    put_vec24(&mut entry, &precert_tbs(leaf.tbs)?);
    let scts = valid(logs, list, PRECERT_ENTRY, &entry, now);
    let current = scts.iter().any(|s| s.2 == LogState::Current);
    let counted: Vec<_> = scts
        .iter()
        .filter(|s| match s.2 {
            LogState::Current => true,
            LogState::Retired(at) => s.3 / 1000 < u64::try_from(at).unwrap_or(0),
        })
        .collect();
    let mut ids: Vec<_> = counted.iter().map(|s| s.0).collect();
    ids.sort_unstable();
    ids.dedup();
    let needed = if leaf.not_after.saturating_sub(leaf.not_before) > SHORT_LIFETIME { 3 } else { 2 };
    Some(current && ids.len() >= needed && two_operators(counted.iter().map(|s| s.1)))
}

fn delivered(logs: &CtLogs, leaf: &Certificate<'_>, presented: &[Option<&[u8]>], now: i64) -> bool {
    let mut entry = Vec::with_capacity(leaf.der.len() + 3);
    put_vec24(&mut entry, leaf.der);
    let mut scts = Vec::new();
    for list in presented.iter().flatten() {
        scts.extend(valid(logs, list, X509_ENTRY, &entry, now));
    }
    // Dos operadores distintos son por fuerza dos registros distintos.
    two_operators(scts.iter().filter(|s| s.2 == LogState::Current).map(|s| s.1))
}
