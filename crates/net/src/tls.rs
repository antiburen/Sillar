//! Negociacion TLS de las conexiones: Schannel (`sillar-sys`) o, con [`crate::Config::own_tls13`]
//! (apagado por defecto, experimental), el cliente TLS 1.3 propio de `sillar-tls`.
//!
//! Sin TLS del sistema (Linux) se usa siempre el propio y la cadena la valida [`crate::roots`]; un
//! servidor que solo hable TLS 1.2 no se puede abrir.
//!
//! Con el propio, la cadena del servidor se valida con la de Windows ([`WindowsVerifier`]: las mismas
//! reglas y la misma revocacion que con Schannel) y ademas con las comprobaciones de la hoja de Chrome
//! ([`sillar_tls::check_leaf`]). Si el servidor solo habla TLS 1.2 ([`sillar_tls::Error::Tls12Only`]: un
//! ServerHello de TLS 1.2 sin marca de rebaja, o [`sillar_tls::Error::VersionRefused`]: la alerta
//! `protocol_version` sin cifrar al primer ClientHello) se repite la conexion con Schannel; cualquier
//! otro fallo, incluida una rebaja marcada por el servidor o esa alerta mas tarde, es definitivo.

use crate::connect::{Sock, Stream};
use crate::error::NetError;
use crate::error::TimeoutPhase;
use crate::roots::{RootsVerifier, system_anchors};
use sillar_sys::tls::{CertificateInfo, ConnectionInfo, HAS_SYSTEM_TLS, TlsError, TlsSessions, TlsStream as SchannelStream, TlsVersion};
use sillar_tls::{CertError, CertVerifier, ClientConfig, VerifiedChain};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};

/// Codigo de Windows para un certificado que no admite el uso pedido (`CERT_E_WRONG_USAGE`): el que se
/// da cuando la hoja pasa la cadena de Windows pero no las comprobaciones de Chrome.
const CERT_E_WRONG_USAGE: u32 = 0x800B_0110;

/// Resultado de la ultima validacion: lo que necesita `sillar-net` para la interfaz (datos de cada
/// certificado) y para el error (el de Windows tal cual).
pub(crate) type Outcome = Result<(Vec<CertificateInfo>, bool), TlsError>;

/// Un verificador que deja el resultado de su ultima validacion.
pub(crate) trait Recorded: Send + Sync {
    fn take(&self) -> Option<Outcome>;
}

/// Verificador con la cadena de certificados de Windows. Uno por conexion: guarda el resultado para
/// la informacion de la conexion y para el error.
#[derive(Default)]
pub(crate) struct WindowsVerifier {
    outcome: Mutex<Option<Outcome>>,
}

impl Recorded for WindowsVerifier {
    fn take(&self) -> Option<Outcome> {
        self.outcome.lock().ok().and_then(|mut g| g.take())
    }
}

fn cert_error(e: &TlsError) -> CertError {
    match e {
        TlsError::Expired(_) => CertError::Expired,
        TlsError::NameMismatch(_) => CertError::NameMismatch,
        TlsError::UntrustedRoot(_) => CertError::UntrustedRoot,
        TlsError::Revoked(_) => CertError::Revoked,
        TlsError::InvalidCertificate { code, .. } => CertError::System(*code),
        _ => CertError::Invalid("certificate validation failed"),
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Validacion de la cadena por el sistema (en las pruebas, otra).
type SystemCheck = fn(&str, &[Vec<u8>]) -> Result<(Vec<CertificateInfo>, bool), TlsError>;

impl WindowsVerifier {
    /// La validacion de `system` y despues las comprobaciones de Chrome sobre la hoja.
    fn verify_with(&self, system: SystemCheck, server_name: &str, chain: &[Vec<u8>], now: i64) -> Result<VerifiedChain, CertError> {
        let Some(leaf_der) = chain.first() else { return Err(CertError::Invalid("empty certificate chain")) };
        let r = system(server_name, chain).and_then(|(infos, checked)| {
            // Las comprobaciones de Chrome sobre la hoja, ademas de las de Windows.
            match sillar_tls::check_leaf(server_name, leaf_der, now) {
                Ok(()) => Ok((infos, checked)),
                Err(e) => {
                    let leaf = infos.first().cloned().map(Box::new);
                    Err(match e {
                        CertError::NameMismatch => TlsError::NameMismatch(leaf),
                        CertError::Expired | CertError::NotYetValid => TlsError::Expired(leaf),
                        _ => TlsError::InvalidCertificate { code: CERT_E_WRONG_USAGE, cert: leaf },
                    })
                }
            }
        });
        let out = match &r {
            Ok((infos, checked)) => Ok(VerifiedChain { chain: infos.iter().map(|c| c.der.clone()).collect(), revocation_checked: *checked }),
            Err(e) => Err(cert_error(e)),
        };
        if let Ok(mut g) = self.outcome.lock() {
            *g = Some(r);
        }
        out
    }
}

impl CertVerifier for WindowsVerifier {
    fn verify(&self, server_name: &str, chain: &[Vec<u8>], now: i64) -> Result<VerifiedChain, CertError> {
        self.verify_with(sillar_sys::tls::verify_chain, server_name, chain, now)
    }
}

/// Flujo con el TLS propio y su informacion, en el formato de la de Schannel.
pub(crate) struct OwnStream {
    pub(crate) stream: sillar_tls::TlsStream<Sock>,
    pub(crate) info: ConnectionInfo,
}

/// Verificador de las pruebas de `sillar-net` (caracteristica `pruebas`), en lugar del de Windows.
#[cfg(any(test, feature = "pruebas"))]
static TEST_VERIFIER: Mutex<Option<Arc<dyn CertVerifier>>> = Mutex::new(None);

/// Solo pruebas (caracteristica `pruebas`): el TLS propio valida con `v` en lugar de con la cadena de
/// Windows (para un servidor de 127.0.0.1 con una CA de prueba). `None` lo deshace.
#[cfg(any(test, feature = "pruebas"))]
pub fn test_tls_verifier(v: Option<Arc<dyn CertVerifier>>) {
    if let Ok(mut g) = TEST_VERIFIER.lock() {
        *g = v;
    }
}

/// Solo pruebas (caracteristica `pruebas`): raices en lugar de las del sistema.
#[cfg(any(test, feature = "pruebas"))]
static TEST_ANCHORS: Mutex<Option<Arc<sillar_crypto::x509::chain::TrustAnchors>>> = Mutex::new(None);

/// Solo pruebas (caracteristica `pruebas`): el TLS propio valida con la cadena propia y estas raices
/// (DER), tambien donde hay validador del sistema. `None` lo deshace.
#[cfg(any(test, feature = "pruebas"))]
pub fn test_tls_anchors(roots: Option<Vec<Vec<u8>>>) {
    test_tls_trust(roots.map(|list| {
        let mut a = sillar_crypto::x509::chain::TrustAnchors::new();
        for der in list {
            a.add(der);
        }
        a
    }));
}

/// Como [`test_tls_anchors`], con las anclas ya montadas (publicas, fechas de desconfianza, lista de
/// registros).
#[cfg(any(test, feature = "pruebas"))]
pub fn test_tls_trust(anchors: Option<sillar_crypto::x509::chain::TrustAnchors>) {
    if let Ok(mut g) = TEST_ANCHORS.lock() {
        *g = anchors.map(Arc::new);
    }
}

/// El verificador de una conexion, de donde sale su resultado y si es la cadena propia.
type Verifier = (Arc<dyn CertVerifier>, Arc<dyn Recorded>, bool);

/// El verificador de una conexion con el TLS propio: la cadena de Windows donde la hay y si no la
/// propia con las raices del sistema.
fn verifier_of_connection() -> Result<Verifier, NetError> {
    #[cfg(any(test, feature = "pruebas"))]
    {
        if let Some(a) = TEST_ANCHORS.lock().ok().and_then(|g| g.clone()) {
            let v = Arc::new(RootsVerifier::new(a));
            return Ok((v.clone(), v, true));
        }
        if let Some(v) = TEST_VERIFIER.lock().ok().and_then(|g| g.clone()) {
            // No deja resultado: la informacion sale de lo que devuelve.
            return Ok((v, Arc::new(WindowsVerifier::default()), false));
        }
    }
    if HAS_SYSTEM_TLS {
        let v = Arc::new(WindowsVerifier::default());
        Ok((v.clone(), v, false))
    } else {
        let v = Arc::new(RootsVerifier::new(system_anchors()?));
        Ok((v.clone(), v, true))
    }
}

/// Resultado del TLS propio.
enum Own {
    Done(Box<OwnStream>),
    /// El servidor solo habla TLS 1.2: hay que repetir con Schannel.
    Fallback,
}

fn own(tcp: TcpStream, host: &str, alpn: &[&[u8]]) -> Result<Own, NetError> {
    let (verifier, recorded, local) = verifier_of_connection()?;
    let mut cfg = ClientConfig::new(verifier);
    cfg.alpn = alpn.iter().map(|a| a.to_vec()).collect();
    cfg.now = Some(now());
    // Con Windows la revocacion la pregunta su cadena; sin ella solo queda la respuesta grapada.
    cfg.ocsp_stapling = local;
    match sillar_tls::TlsStream::connect(Sock::new(tcp), Arc::new(cfg), host) {
        Ok(s) => {
            let i = s.info().cloned().ok_or(NetError::Protocol("TLS: sin datos de la conexion".into()))?;
            let chain = match recorded.take() {
                Some(Ok((infos, _))) => infos,
                // Con el verificador de pruebas no hay datos: los de la cadena recibida.
                _ => i.verified.chain.iter().map(|der| CertificateInfo { der: der.clone(), ..empty_info() }).collect(),
            };
            let info = ConnectionInfo {
                version: TlsVersion::Tls13,
                cipher_suite: i.cipher_suite.name().to_string(),
                alpn: i.alpn.clone(),
                chain,
                revocation_checked: i.verified.revocation_checked,
            };
            Ok(Own::Done(Box::new(OwnStream { stream: s, info })))
        }
        Err(sillar_tls::Error::Tls12Only) | Err(sillar_tls::Error::VersionRefused) => Ok(Own::Fallback),
        Err(sillar_tls::Error::Certificate(c)) => Err(match recorded.take() {
            Some(Err(e)) => NetError::from_tls(e),
            _ => NetError::from_tls(match c {
                CertError::Expired | CertError::NotYetValid => TlsError::Expired(None),
                CertError::NameMismatch => TlsError::NameMismatch(None),
                CertError::UntrustedRoot => TlsError::UntrustedRoot(None),
                CertError::Revoked => TlsError::Revoked(None),
                CertError::System(code) => TlsError::InvalidCertificate { code, cert: None },
                CertError::Invalid(_) => TlsError::InvalidCertificate { code: CERT_E_WRONG_USAGE, cert: None },
            }),
        }),
        Err(sillar_tls::Error::Io(e)) => Err(NetError::from_io(&e, TimeoutPhase::Tls)),
        Err(sillar_tls::Error::UnexpectedEof) => Err(NetError::ConnectionClosed),
        Err(e) => Err(NetError::Protocol(e.to_string())),
    }
}

fn empty_info() -> CertificateInfo {
    CertificateInfo {
        subject: String::new(),
        issuer: String::new(),
        not_before: 0,
        not_after: 0,
        serial_hex: String::new(),
        sha256: [0; 32],
        dns_names: Vec::new(),
        der: Vec::new(),
    }
}

/// Contextos de sesiones TLS como mucho por cliente.
const MAX_TLS_CONTEXTS: usize = 256;

/// Las sesiones TLS del sistema, separadas como el fondo de conexiones (sitio de nivel superior y
/// modo de credenciales), como Chrome: el ticket recibido en un contexto no se ofrece en otro. Cada
/// cliente (perfil, incognito) tiene las suyas y se van con el.
#[derive(Default)]
pub(crate) struct TlsContexts(Mutex<Vec<((String, bool), TlsSessions)>>);

impl TlsContexts {
    /// `None` si el sistema no da unas: la conexion va aparte.
    pub(crate) fn of(&self, partition: String, credentials: bool) -> Option<TlsSessions> {
        let key = (partition, credentials);
        let mut list = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // El ultimo usado, al final; sobra el primero.
        let sessions = match list.iter().position(|(k, _)| *k == key) {
            Some(i) => list.remove(i).1,
            None => TlsSessions::new().ok()?,
        };
        if list.len() >= MAX_TLS_CONTEXTS {
            list.remove(0);
        }
        list.push((key, sessions.clone()));
        Some(sessions)
    }

    pub(crate) fn forget(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Negocia TLS sobre `tcp` con `host` (sin corchetes). Con `own_tls13`, primero el propio y, si el
/// servidor solo habla TLS 1.2, Schannel sobre una conexion nueva de `reconnect`.
pub(crate) fn handshake(
    tcp: TcpStream,
    host: &str,
    alpn: &[&[u8]],
    own_tls13: bool,
    sessions: Option<TlsSessions>,
    reconnect: impl FnOnce() -> Result<TcpStream, NetError>,
) -> Result<Stream, NetError> {
    let tcp = if own_tls13 || !HAS_SYSTEM_TLS {
        match own(tcp, host, alpn)? {
            Own::Done(s) => return Ok(Stream::Own(s)),
            Own::Fallback if !HAS_SYSTEM_TLS => return Err(NetError::Protocol("TLS: el servidor no habla TLS 1.3, lo unico soportado en este sistema".into())),
            Own::Fallback => reconnect()?,
        }
    } else {
        tcp
    };
    let tls = match &sessions {
        Some(s) => SchannelStream::connect_in(Sock::new(tcp), host, alpn, s),
        None => SchannelStream::connect_apart(Sock::new(tcp), host, alpn),
    }
    .map_err(NetError::from_tls)?;
    Ok(Stream::Tls(Box::new(tls)))
}

/// Resultado de [`test_tls_probe`].
#[cfg(feature = "pruebas")]
#[derive(Debug, Clone)]
pub struct TlsProbe {
    /// `true` si lo negocio el TLS propio; `false` si fue Schannel (directamente o tras volver).
    pub own: bool,
    pub version: TlsVersion,
    pub cipher_suite: String,
    pub alpn: Option<Vec<u8>>,
    pub revocation_checked: bool,
}

/// Solo pruebas y medidas (caracteristica `pruebas`): una conexion TCP a `host:443` y un handshake TLS
/// (sin HTTP), con el propio (`own`) o con Schannel, con el ALPN del navegador.
#[cfg(feature = "pruebas")]
pub fn test_tls_probe(host: &str, port: u16, own: bool, timeout: std::time::Duration) -> Result<TlsProbe, NetError> {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let open = || -> Result<TcpStream, NetError> {
        let addrs = crate::connect::resolve(host, port, timeout, &cancel)?;
        let tcp = crate::connect::connect(addrs, timeout, &cancel, &|_| true)?;
        let _ = tcp.set_read_timeout(Some(timeout));
        let _ = tcp.set_write_timeout(Some(timeout));
        Ok(tcp)
    };
    let mut s = handshake(open()?, host, crate::fetch::ALPN, own, None, open)?;
    let i = s.tls_info().cloned().ok_or(NetError::ConnectionClosed)?;
    let own = matches!(s, Stream::Own(_));
    s.shutdown();
    Ok(TlsProbe { own, version: i.version, cipher_suite: i.cipher_suite, alpn: i.alpn, revocation_checked: i.revocation_checked })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_crypto::fachada::{self, Curve};
    use sillar_tls::server::Ca;

    /// Hora fija (2026-06-01).
    const NOW: i64 = 1_780_272_000;

    /// Un sistema que acepta cualquier cadena: lo que quede lo rechazan las comprobaciones de Chrome.
    fn accept_all(_: &str, chain: &[Vec<u8>]) -> Result<(Vec<CertificateInfo>, bool), TlsError> {
        Ok((chain.iter().map(|der| CertificateInfo { der: der.clone(), ..empty_info() }).collect(), true))
    }

    /// En Windows valida siempre el sistema (y por eso no se pide OCSP grapado: el ClientHello no
    /// cambia); sin TLS del sistema, la cadena propia.
    #[test]
    fn que_cadena_valida_en_cada_sistema() {
        let (_, _, own_chain) = verifier_of_connection().unwrap();
        assert_eq!(own_chain, cfg!(not(windows)));
    }

    #[test]
    fn verificador_de_windows_aplica_check_leaf() {
        let ca = Ca::new();
        let key = fachada::ec_generate(Curve::P256).unwrap();
        let v = WindowsVerifier::default();
        // Con subjectAltName para el nombre: vale.
        let good = ca.issue(&key, &["prueba.test"], NOW - 86_400, NOW + 86_400);
        assert!(v.verify_with(accept_all, "prueba.test", &[good], NOW).is_ok());
        // Solo con el nombre en el CN (sin subjectAltName): el sistema la aceptaria, Chrome no.
        let cn_only = ca.issue(&key, &[], NOW - 86_400, NOW + 86_400);
        assert_eq!(v.verify_with(accept_all, "x", &[cn_only], NOW), Err(CertError::NameMismatch));
        assert!(matches!(v.take(), Some(Err(TlsError::NameMismatch(_)))));
        // Caducada aunque el sistema diga que no.
        let old = ca.issue(&key, &["prueba.test"], NOW - 10 * 86_400, NOW - 86_400);
        assert_eq!(v.verify_with(accept_all, "prueba.test", &[old], NOW), Err(CertError::Expired));
        // Cadena vacia: error, no un panico.
        assert!(matches!(v.verify_with(accept_all, "prueba.test", &[], NOW), Err(CertError::Invalid(_))));
    }
}
