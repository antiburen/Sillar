//! Validacion del certificado donde no hay validador del sistema (Linux): la cadena propia
//! (`sillar_crypto::x509::chain`) contra la lista propia de autoridades, recortada y ampliada por lo
//! que digan la distribucion y el administrador (`sillar_crypto::x509::roots`). Los errores salen
//! como los de Windows. No hay revocacion en linea: solo cuenta la respuesta OCSP grapada.

use crate::error::NetError;
use crate::tls::{Outcome, Recorded};
use sillar_crypto::prim::Sha256;
use sillar_crypto::x509::chain::{self, ChainError, Request, TrustAnchors};
use sillar_crypto::x509::{Certificate, display_name, roots};
use sillar_sys::tls::{CertificateInfo, TlsError, TrustFiles};
use sillar_tls::{CertError, CertVerifier, VerifiedChain};
use std::sync::{Arc, Mutex};

// Codigos de Windows para lo que no tiene un error propio.
const CERT_E_CRITICAL: u32 = 0x800B_0105;
const CERT_E_WRONG_USAGE: u32 = 0x800B_0110;
const CERT_E_INVALID_NAME: u32 = 0x800B_0114;
const TRUST_E_BASIC_CONSTRAINTS: u32 = 0x8009_6019;
const NTE_BAD_ALGID: u32 = 0x8009_0008;
const CRYPT_E_ASN1_BADTAG: u32 = 0x8009_310B;
const CRYPT_E_NO_REVOCATION_CHECK: u32 = 0x8009_2012;
const CERT_E_VALIDITYPERIODNESTING: u32 = 0x800B_0102;

/// Las anclas, cargadas una vez por proceso y compartidas por todas las conexiones. Sin ninguna no
/// se conecta.
pub(crate) fn system_anchors() -> Result<Arc<TrustAnchors>, NetError> {
    static LOADED: Mutex<Option<Arc<TrustAnchors>>> = Mutex::new(None);
    let mut loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(a) = loaded.as_ref() {
        return Ok(a.clone());
    }
    let a = Arc::new(anchors_from(sillar_sys::tls::trust_files())?);
    *loaded = Some(a.clone());
    Ok(a)
}

fn anchors_from(files: std::io::Result<TrustFiles>) -> Result<TrustAnchors, NetError> {
    let files = files.map_err(|e| NetError::Config(format!("no se pueden leer las autoridades de certificacion del sistema: {e}")))?;
    let list = roots::List::decode(roots::BUILTIN).ok_or_else(|| NetError::Config("la lista propia de autoridades no se lee".into()))?;
    let anchors = roots::trust_anchors(&list, &files);
    if anchors.is_unreadable() {
        return Err(NetError::Config("un certificado marcado como no fiable por el sistema no se puede leer".into()));
    }
    if anchors.is_empty() {
        return Err(NetError::Config("el sistema no deja ninguna autoridad de certificacion en la que confiar".into()));
    }
    Ok(anchors)
}

/// Verificador de una conexion: guarda el resultado, como el de Windows.
pub(crate) struct RootsVerifier {
    anchors: Arc<TrustAnchors>,
    outcome: Mutex<Option<Outcome>>,
}

impl RootsVerifier {
    pub(crate) fn new(anchors: Arc<TrustAnchors>) -> RootsVerifier {
        RootsVerifier { anchors, outcome: Mutex::new(None) }
    }
}

impl Recorded for RootsVerifier {
    fn take(&self) -> Option<Outcome> {
        self.outcome.lock().ok().and_then(|mut g| g.take())
    }
}

impl CertVerifier for RootsVerifier {
    fn verify(&self, server_name: &str, chain: &[Vec<u8>], now: i64) -> Result<VerifiedChain, CertError> {
        self.verify_stapled(server_name, chain, now, None)
    }

    fn verify_stapled(&self, server_name: &str, chain: &[Vec<u8>], now: i64, ocsp: Option<&[u8]>) -> Result<VerifiedChain, CertError> {
        self.verify_with_scts(server_name, chain, now, ocsp, None)
    }

    fn wants_scts(&self) -> bool {
        self.anchors.has_ct_logs()
    }

    fn verify_with_scts(&self, server_name: &str, chain: &[Vec<u8>], now: i64, ocsp: Option<&[u8]>, scts: Option<&[u8]>) -> Result<VerifiedChain, CertError> {
        let result = chain::verify_server(&self.anchors, chain, Request { server_name, now, ocsp, scts });
        let (out, record) = match result {
            Ok(v) => {
                // Sin los datos de cada certificado no se da por buena (no pasa: se acaban de leer).
                match v.chain.iter().map(|der| info_of(der)).collect::<Option<Vec<_>>>() {
                    Some(infos) => (Ok(VerifiedChain { chain: v.chain, revocation_checked: v.revocation_checked }), Ok((infos, v.revocation_checked))),
                    None => (Err(CertError::Invalid("unreadable certificate")), Err(TlsError::Protocol("certificado ilegible"))),
                }
            }
            Err(e) => {
                let leaf = chain.first().and_then(|der| info_of(der)).map(Box::new);
                let (alert, error) = errors(e, leaf);
                (Err(alert), Err(error))
            }
        };
        if let Ok(mut g) = self.outcome.lock() {
            *g = Some(record);
        }
        out
    }
}

/// El error para el TLS (la alerta) y el que ve el usuario.
fn errors(e: ChainError, leaf: Option<Box<CertificateInfo>>) -> (CertError, TlsError) {
    let other = |why, code, cert| (CertError::Invalid(why), TlsError::InvalidCertificate { code, cert });
    match e {
        ChainError::Expired => (CertError::Expired, TlsError::Expired(leaf)),
        ChainError::NotYetValid => (CertError::NotYetValid, TlsError::Expired(leaf)),
        ChainError::NameMismatch => (CertError::NameMismatch, TlsError::NameMismatch(leaf)),
        ChainError::UnknownAuthority => (CertError::UntrustedRoot, TlsError::UntrustedRoot(leaf)),
        ChainError::Revoked => (CertError::Revoked, TlsError::Revoked(leaf)),
        ChainError::Distrusted | ChainError::DistrustedAfter => (CertError::UntrustedRoot, TlsError::Distrusted(leaf)),
        ChainError::CtRequired => (CertError::Invalid("certificate transparency required"), TlsError::CtRequired(leaf)),
        ChainError::MissingStaple => other("required OCSP staple is missing", CRYPT_E_NO_REVOCATION_CHECK, leaf),
        ChainError::ValidityTooLong => other("validity too long", CERT_E_VALIDITYPERIODNESTING, leaf),
        ChainError::WeakSignature => other("weak signature algorithm", NTE_BAD_ALGID, leaf),
        ChainError::WeakKey => other("weak or unsupported key", NTE_BAD_ALGID, leaf),
        ChainError::NameConstraints => other("name constraints", CERT_E_INVALID_NAME, leaf),
        ChainError::BasicConstraints => other("basic constraints", TRUST_E_BASIC_CONSTRAINTS, leaf),
        ChainError::KeyUsage | ChainError::ExtendedKeyUsage => other("key usage", CERT_E_WRONG_USAGE, leaf),
        ChainError::CriticalExtension => other("unknown critical extension", CERT_E_CRITICAL, leaf),
        ChainError::Malformed | ChainError::Invalid => other("malformed certificate", CRYPT_E_ASN1_BADTAG, leaf),
        ChainError::TooComplex => other("certificate chain too complex", CRYPT_E_ASN1_BADTAG, leaf),
    }
}

/// Los datos de un certificado para la interfaz. `None` si no se lee.
fn info_of(der: &[u8]) -> Option<CertificateInfo> {
    let c = Certificate::parse(der).ok()?;
    Some(CertificateInfo {
        subject: display_name(c.subject),
        issuer: display_name(c.issuer),
        not_before: c.not_before,
        not_after: c.not_after,
        serial_hex: c.serial.iter().map(|b| format!("{b:02X}")).collect(),
        sha256: Sha256::digest(der),
        dns_names: c.extensions.dns_names.iter().take(1000).map(|n| String::from_utf8_lossy(n).into_owned()).collect(),
        der: der.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sin_raices_no_hay_verificador() {
        let bundle = |pem: &[u8]| Ok(TrustFiles { bundle: Some(pem.to_vec()), ..TrustFiles::default() });
        for files in [Err(std::io::ErrorKind::PermissionDenied.into()), bundle(b""), bundle(b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n")]
        {
            assert!(matches!(anchors_from(files), Err(NetError::Config(_))));
        }
    }

    /// Sin fichero de la distribucion vale la lista propia entera.
    #[test]
    fn sin_fichero_de_la_distribucion_la_lista_propia() {
        let list = roots::List::decode(roots::BUILTIN).unwrap();
        let anchors = anchors_from(Ok(TrustFiles::default())).unwrap();
        assert!(list.trusted.len() > 100, "{}", list.trusted.len());
        assert_eq!((anchors.len(), anchors.public_len()), (list.trusted.len(), list.trusted.len()));
    }

    #[test]
    fn sin_respuesta_grapada_tambien_valida() {
        let verifier = RootsVerifier::new(Arc::new(TrustAnchors::new()));
        assert!(verifier.verify("a.test", &[vec![0x30, 0]], 0).is_err());
    }

    #[test]
    fn cada_error_sale_como_en_windows() {
        let kind = |e| NetError::from_tls(errors(e, None).1);
        let is = |e, want| assert!(matches!(kind(e), NetError::Certificate { kind, .. } if kind == want), "{e:?}: {:?}", kind(e));
        is(ChainError::Expired, crate::CertErrorKind::Expired);
        is(ChainError::NotYetValid, crate::CertErrorKind::Expired);
        is(ChainError::NameMismatch, crate::CertErrorKind::NameMismatch);
        is(ChainError::UnknownAuthority, crate::CertErrorKind::UntrustedRoot);
        is(ChainError::Revoked, crate::CertErrorKind::Revoked);
        is(ChainError::Distrusted, crate::CertErrorKind::Distrusted);
        is(ChainError::DistrustedAfter, crate::CertErrorKind::Distrusted);
        is(ChainError::CtRequired, crate::CertErrorKind::CtRequired);
        is(ChainError::WeakSignature, crate::CertErrorKind::Invalid(NTE_BAD_ALGID));
        is(ChainError::NameConstraints, crate::CertErrorKind::Invalid(CERT_E_INVALID_NAME));
        is(ChainError::TooComplex, crate::CertErrorKind::Invalid(CRYPT_E_ASN1_BADTAG));
        is(ChainError::MissingStaple, crate::CertErrorKind::Invalid(CRYPT_E_NO_REVOCATION_CHECK));
        is(ChainError::ValidityTooLong, crate::CertErrorKind::Invalid(CERT_E_VALIDITYPERIODNESTING));
    }
}
