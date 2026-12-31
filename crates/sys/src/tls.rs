//! Cliente TLS del sistema.
//!
//! En Windows es Schannel (`tls/windows.rs`), que valida siempre la cadena y el nombre del servidor.
//! En Linux no hay ninguno (`tls/linux.rs`): conectar y validar una cadena fallan; de aqui solo salen
//! los ficheros de autoridades de la distribucion y del administrador ([`trust_files`]).

use std::fmt;
use std::io::{self, Read, Write};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;

#[cfg(all(windows, feature = "pruebas"))]
pub use windows::set_test_root;

/// Si el sistema trae su cliente TLS y valida los certificados. Sin el, quien conecta usa el TLS y
/// la cadena propios, con la lista propia de autoridades y lo que diga [`trust_files`].
pub const HAS_SYSTEM_TLS: bool = cfg!(windows);

/// Mayor fichero de raices que se lee.
pub const MAX_ROOT_BUNDLE: usize = 4 * 1024 * 1024;

/// Mayor numero de entradas que se miran en las carpetas de autoridades.
pub const MAX_TRUST_ENTRIES: usize = 2048;
/// Mayor tamano de lo leido en las carpetas de autoridades.
pub const MAX_TRUST_BYTES: usize = 16 * 1024 * 1024;

/// Lo que la distribucion y el administrador dicen de las autoridades, sin interpretar. Los
/// formatos (PEM, DER, `TRUSTED CERTIFICATE` y p11-kit) los lee quien valida.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TrustFiles {
    /// El fichero PEM de la distribucion; `None` si no hay ninguno.
    pub bundle: Option<Vec<u8>>,
    /// Ficheros de las carpetas de anclas del administrador.
    pub added: Vec<Vec<u8>>,
    /// Ficheros del administrador en los que solo es ancla lo marcado como de confianza.
    pub added_marked: Vec<Vec<u8>>,
    /// Ficheros de las carpetas de no fiables: nada de lo que hay en ellos vale.
    pub blocked: Vec<Vec<u8>>,
    /// Ficheros de la distribucion de los que solo cuenta lo marcado como no fiable.
    pub marked: Vec<Vec<u8>>,
}

/// Los ficheros de autoridades. Se leen, no se ejecuta nada. Falla si no se puede leer algo que
/// pueda quitar confianza. En Windows no hay: las tiene su validador.
pub fn trust_files() -> io::Result<TrustFiles> {
    #[cfg(target_os = "linux")]
    {
        linux::trust_files(std::path::Path::new("/"))
    }
    #[cfg(windows)]
    {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Mayor numero de certificados que acepta [`verify_chain`].
pub const MAX_CHAIN: usize = 16;
/// Mayor tamano de un certificado para [`verify_chain`].
pub const MAX_CERT_DER: usize = 64 * 1024;

/// Version de TLS negociada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsVersion {
    Tls12,
    Tls13,
    /// Mascara `SP_PROT_*` no reconocida.
    Other(u32),
}

impl fmt::Display for TlsVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TlsVersion::Tls12 => f.write_str("TLS 1.2"),
            TlsVersion::Tls13 => f.write_str("TLS 1.3"),
            TlsVersion::Other(v) => write!(f, "TLS (0x{v:X})"),
        }
    }
}

/// Datos de un certificado, para mostrarlos en la interfaz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificateInfo {
    /// Nombre X.500 del sujeto (`CN=..., O=..., C=..`).
    pub subject: String,
    pub issuer: String,
    /// Inicio de validez, segundos Unix.
    pub not_before: i64,
    /// Fin de validez, segundos Unix.
    pub not_after: i64,
    /// Numero de serie en hexadecimal (orden de red, mayusculas).
    pub serial_hex: String,
    /// Huella SHA-256 del DER.
    pub sha256: [u8; 32],
    /// Nombres DNS del certificado (SAN, o el CN si no hay SAN).
    pub dns_names: Vec<String>,
    pub der: Vec<u8>,
}

/// Informacion de seguridad de una conexion establecida.
#[derive(Debug, Clone)]
pub struct ConnectionInfo {
    pub version: TlsVersion,
    /// Nombre IANA de la suite, p. ej. `TLS_AES_128_GCM_SHA256`.
    pub cipher_suite: String,
    /// Protocolo ALPN elegido por el servidor.
    pub alpn: Option<Vec<u8>>,
    /// Cadena validada, la hoja primero.
    pub chain: Vec<CertificateInfo>,
    /// `false` si no se pudo confirmar la revocacion (sin respuesta del servidor OCSP/CRL).
    pub revocation_checked: bool,
}

/// Error de TLS. Los de certificado llevan los datos de la hoja cuando se conocen.
#[derive(Debug)]
pub enum TlsError {
    Expired(Option<Box<CertificateInfo>>),
    NameMismatch(Option<Box<CertificateInfo>>),
    UntrustedRoot(Option<Box<CertificateInfo>>),
    Revoked(Option<Box<CertificateInfo>>),
    /// La autoridad ya no es de confianza para este certificado (solo la cadena propia).
    Distrusted(Option<Box<CertificateInfo>>),
    /// Faltan los SCT de Certificate Transparency (solo la cadena propia).
    CtRequired(Option<Box<CertificateInfo>>),
    InvalidCertificate {
        code: u32,
        cert: Option<Box<CertificateInfo>>,
    },
    /// Fallo de Schannel (SECURITY_STATUS).
    Handshake(u32),
    Io(io::Error),
    Protocol(&'static str),
}

impl TlsError {
    /// Certificado de la hoja asociado al error, si lo hay.
    pub fn certificate(&self) -> Option<&CertificateInfo> {
        match self {
            TlsError::Expired(c)
            | TlsError::NameMismatch(c)
            | TlsError::UntrustedRoot(c)
            | TlsError::Revoked(c)
            | TlsError::Distrusted(c)
            | TlsError::CtRequired(c)
            | TlsError::InvalidCertificate { cert: c, .. } => c.as_deref(),
            _ => None,
        }
    }

    /// `true` si el error es de validacion del certificado.
    pub fn is_certificate_error(&self) -> bool {
        matches!(
            self,
            TlsError::Expired(_)
                | TlsError::NameMismatch(_)
                | TlsError::UntrustedRoot(_)
                | TlsError::Revoked(_)
                | TlsError::Distrusted(_)
                | TlsError::CtRequired(_)
                | TlsError::InvalidCertificate { .. }
        )
    }
}

impl fmt::Display for TlsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TlsError::Expired(_) => f.write_str("certificado caducado o aun no valido"),
            TlsError::NameMismatch(_) => f.write_str("el certificado no corresponde al nombre del servidor"),
            TlsError::UntrustedRoot(_) => f.write_str("certificado emitido por una raiz no fiable"),
            TlsError::Revoked(_) => f.write_str("certificado revocado"),
            TlsError::Distrusted(_) => f.write_str("certificado de una autoridad que ya no es de confianza"),
            TlsError::CtRequired(_) => f.write_str("certificado sin Certificate Transparency"),
            TlsError::InvalidCertificate { code, .. } => {
                write!(f, "certificado no valido (0x{code:08X})")
            }
            TlsError::Handshake(c) => write!(f, "fallo del apreton de manos TLS (0x{c:08X})"),
            TlsError::Io(e) => write!(f, "error de E/S en TLS: {e}"),
            TlsError::Protocol(m) => write!(f, "error de protocolo TLS: {m}"),
        }
    }
}

impl std::error::Error for TlsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            TlsError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for TlsError {
    fn from(e: io::Error) -> Self {
        TlsError::Io(e)
    }
}

impl From<TlsError> for io::Error {
    fn from(e: TlsError) -> Self {
        match e {
            TlsError::Io(e) => e,
            other => io::Error::other(other),
        }
    }
}

/// Las sesiones TLS que se pueden reanudar: las de las conexiones abiertas con este valor (o con
/// una copia suya) y ninguna otra. Se olvidan cuando se suelta.
#[derive(Clone)]
pub struct TlsSessions(os::Sessions);

impl TlsSessions {
    pub fn new() -> Result<TlsSessions, TlsError> {
        os::Sessions::new().map(TlsSessions)
    }
}

/// Una conexion TLS de cliente sobre `stream`.
pub struct TlsStream<S>(os::TlsStream<S>);

impl<S: Read + Write> TlsStream<S> {
    /// Negocia TLS con `server_name` (nombre ASCII o IP literal sin corchetes), ofreciendo `alpn`. La
    /// validacion del certificado es obligatoria.
    pub fn connect(stream: S, server_name: &str, alpn: &[&[u8]]) -> Result<TlsStream<S>, TlsError> {
        os::TlsStream::connect(stream, server_name, alpn).map(TlsStream)
    }

    /// Como [`TlsStream::connect`], reanudando solo las sesiones de `sessions`.
    pub fn connect_in(stream: S, server_name: &str, alpn: &[&[u8]], sessions: &TlsSessions) -> Result<TlsStream<S>, TlsError> {
        os::TlsStream::connect_in(stream, server_name, alpn, &sessions.0).map(TlsStream)
    }

    /// Como [`TlsStream::connect`], con credenciales solo para esta conexion: no reanuda la sesion de
    /// ninguna otra ni deja la suya. En Linux, que no tiene TLS del sistema, es lo mismo.
    pub fn connect_apart(stream: S, server_name: &str, alpn: &[&[u8]]) -> Result<TlsStream<S>, TlsError> {
        #[cfg(windows)]
        return os::TlsStream::connect_apart(stream, server_name, alpn).map(TlsStream);
        #[cfg(not(windows))]
        Self::connect(stream, server_name, alpn)
    }

    pub fn info(&self) -> &ConnectionInfo {
        self.0.info()
    }

    pub fn get_ref(&self) -> &S {
        self.0.get_ref()
    }

    pub fn get_mut(&mut self) -> &mut S {
        self.0.get_mut()
    }

    /// Avisa al servidor del cierre.
    pub fn shutdown(&mut self) -> io::Result<()> {
        self.0.shutdown()
    }
}

impl<S: Read + Write> Read for TlsStream<S> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.0.read(out)
    }
}

impl<S: Read + Write> Write for TlsStream<S> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl<S> fmt::Debug for TlsStream<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Valida una cadena DER recibida por otro cliente TLS (la hoja primero) para `server_name`, con las
/// mismas reglas que [`TlsStream`]. Devuelve la cadena construida y si la revocacion quedo comprobada.
pub fn verify_chain(server_name: &str, chain: &[Vec<u8>]) -> Result<(Vec<CertificateInfo>, bool), TlsError> {
    os::verify_chain(server_name, chain)
}

/// Deja cargado lo que la primera validacion tardaria en cargar.
pub fn prepare_verifier() {
    os::prepare_verifier();
}
