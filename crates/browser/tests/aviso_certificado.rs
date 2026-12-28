//! La pagina de aviso de un certificado dice por que se rechaza, con los codigos de Chrome.
#![forbid(unsafe_code)]

use sillar::strings::{cert_code, cert_page_text, cert_text};
use sillar_net::CertErrorKind;

#[test]
fn el_aviso_dice_el_motivo() {
    let host = "a.example";
    let plain = cert_page_text(CertErrorKind::UntrustedRoot, host);
    assert_eq!(plain, cert_text(host));
    let mut reasons = Vec::new();
    for (kind, code) in
        [(CertErrorKind::Distrusted, "NET::ERR_CERT_AUTHORITY_INVALID"), (CertErrorKind::CtRequired, "NET::ERR_CERTIFICATE_TRANSPARENCY_REQUIRED")]
    {
        assert_eq!(cert_code(kind), code);
        let text = cert_page_text(kind, host);
        assert!(text.starts_with(&plain) && text.len() > plain.len(), "{text}");
        reasons.push(text);
    }
    assert_ne!(reasons[0], reasons[1]);
}
