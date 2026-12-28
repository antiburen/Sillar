//! La criptografia del sistema, detras de un rasgo, y el sellado de secretos del perfil.
//!
//! Solo la llama `sillar-crypto`, que es la puerta de los demas crates (lo comprueba `cargo x comprobar`). En Windows
//! es CNG y DPAPI (`crypto/windows.rs`, `crypto/keys.rs`). En Linux no hay ninguna que se use: [`system_crypto`] da
//! `None` y `sillar-crypto` pone la propia; [`protect`] y [`unprotect`] contestan que no estan, y sella
//! `sillar_crypto::seal` con una clave que guarda el perfil (`secret`). El azar es de [`crate::random`] y el
//! borrado, de [`crate::memory::wipe`].

use std::fmt;

use crate::memory::wipe;

#[cfg(windows)]
mod ffi;
#[cfg(windows)]
pub mod keys;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(windows)]
use windows as os;

pub use os::{protect, unprotect};

/// Si este sistema sella datos con la sesion del usuario (`protect`). Donde no, lo sellado que no se abre no se da
/// nunca por perdido ([`crate::replace::lost`]).
pub const SEALS: bool = cfg!(windows);
#[cfg(windows)]
pub use windows::{Hasher, hash, sha256};

/// Error de una llamada criptografica: NTSTATUS (CNG), codigo de `GetLastError` (DPAPI) o
/// [`CryptoError::UNAVAILABLE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CryptoError(pub u32);

impl CryptoError {
    /// El sistema no tiene la operacion (o no dio azar).
    pub const UNAVAILABLE: CryptoError = CryptoError(u32::MAX);
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "error criptografico del sistema 0x{:08X}", self.0)
    }
}

impl std::error::Error for CryptoError {}

/// Rellena `buf` con bytes aleatorios del sistema ([`crate::random`]).
pub fn random_bytes(buf: &mut [u8]) -> Result<(), CryptoError> {
    crate::random::bytes(buf).map_err(|_| CryptoError::UNAVAILABLE)
}

/// Un `u64` aleatorio criptograficamente seguro.
pub fn random_u64() -> Result<u64, CryptoError> {
    crate::random::u64().map_err(|_| CryptoError::UNAVAILABLE)
}

/// Algoritmos de resumen disponibles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HashAlg {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
    /// Solo para comprobar sumas publicadas (vectores de conformidad); no es seguro.
    Md5,
}

impl HashAlg {
    /// Longitud del resumen en bytes.
    pub const fn output_len(self) -> usize {
        match self {
            HashAlg::Sha1 => 20,
            HashAlg::Sha256 => 32,
            HashAlg::Sha384 => 48,
            HashAlg::Sha512 => 64,
            HashAlg::Md5 => 16,
        }
    }
}

/// Curvas de NIST.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Curve {
    P256,
    P384,
    P521,
}

impl Curve {
    /// Bytes de una coordenada o de la clave privada.
    pub const fn size(self) -> usize {
        match self {
            Curve::P256 => 32,
            Curve::P384 => 48,
            Curve::P521 => 66,
        }
    }
}

/// Clave privada de curva eliptica: escalar `d` y punto publico (`x`, `y`), big-endian y del tamano
/// de la curva.
pub struct EcPrivate {
    pub d: Vec<u8>,
    pub x: Vec<u8>,
    pub y: Vec<u8>,
}

impl Drop for EcPrivate {
    fn drop(&mut self) {
        wipe(&mut self.d);
    }
}

/// Clave publica RSA: modulo y exponente, big-endian sin ceros a la izquierda.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RsaPublic {
    pub n: Vec<u8>,
    pub e: Vec<u8>,
}

/// Clave privada RSA con sus parametros CRT, big-endian.
pub struct RsaPrivate {
    pub n: Vec<u8>,
    pub e: Vec<u8>,
    pub d: Vec<u8>,
    pub p: Vec<u8>,
    pub q: Vec<u8>,
    pub dp: Vec<u8>,
    pub dq: Vec<u8>,
    pub qi: Vec<u8>,
}

impl Drop for RsaPrivate {
    fn drop(&mut self) {
        for v in [&mut self.d, &mut self.p, &mut self.q, &mut self.dp, &mut self.dq, &mut self.qi] {
            wipe(v);
        }
    }
}

/// Relleno de una firma RSA.
#[derive(Clone, Copy, Debug)]
pub enum RsaSignPad {
    Pkcs1,
    Pss { salt: u32 },
}

/// Una clave AES-GCM del sistema ya preparada, para muchas operaciones seguidas.
pub trait SystemGcm: Send {
    fn encrypt(&self, iv: &[u8], aad: &[u8], data: &[u8]) -> Result<(Vec<u8>, [u8; 16]), CryptoError>;
    fn decrypt(&self, iv: &[u8], aad: &[u8], data: &[u8], tag: &[u8; 16]) -> Result<Vec<u8>, CryptoError>;
}

macro_rules! system_crypto {
    ($(fn $f:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => {
        /// Lo que `sillar-crypto` pide a la criptografia del sistema mientras la use. Las claves entran y salen como
        /// bytes big-endian; cada metodo es la funcion del mismo nombre de `keys` (`hash_parts`: el resumen de las
        /// partes seguidas).
        pub trait SystemCrypto: Sync {
            $(fn $f(&self, $($a: $t),*) -> $r;)*
        }

        #[cfg(windows)]
        impl SystemCrypto for windows::Cng {
            $(fn $f(&self, $($a: $t),*) -> $r {
                windows::$f($($a),*)
            })*
        }
    };
}

system_crypto! {
    fn hash_parts(alg: HashAlg, parts: &[&[u8]]) -> Result<Vec<u8>, CryptoError>;
    fn hmac(alg: HashAlg, key: &[u8], data: &[u8]) -> Result<Vec<u8>, CryptoError>;
    fn aes_gcm(key: &[u8]) -> Result<Box<dyn SystemGcm>, CryptoError>;
    fn aes_cbc_encrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, CryptoError>;
    fn aes_cbc_decrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, CryptoError>;
    fn aes_cbc_raw(key: &[u8], iv: &[u8], data: &[u8], encrypt: bool) -> Result<Vec<u8>, CryptoError>;
    fn rc4_legacy_pdf(key: &[u8], data: &[u8]) -> Result<Vec<u8>, CryptoError>;
    fn pbkdf2_stoppable(alg: HashAlg, password: &[u8], salt: &[u8], iterations: u64, out: &mut [u8], stop: &dyn Fn() -> bool) -> Result<bool, CryptoError>;
    fn ec_generate(curve: Curve) -> Result<EcPrivate, CryptoError>;
    fn ec_public_valid(curve: Curve, x: &[u8], y: &[u8]) -> bool;
    fn ec_public_from_private(curve: Curve, d: &[u8]) -> Result<EcPrivate, CryptoError>;
    fn ecdsa_sign(curve: Curve, key: &EcPrivate, digest: &[u8]) -> Result<Vec<u8>, CryptoError>;
    fn ecdsa_verify(curve: Curve, x: &[u8], y: &[u8], digest: &[u8], sig: &[u8]) -> Result<bool, CryptoError>;
    fn ecdh(curve: Curve, key: &EcPrivate, px: &[u8], py: &[u8]) -> Result<Vec<u8>, CryptoError>;
    fn rsa_generate(bits: u32) -> Result<RsaPrivate, CryptoError>;
    fn rsa_private_valid(key: &RsaPrivate) -> bool;
    fn rsa_private_roundtrip(key: &RsaPrivate) -> Result<RsaPrivate, CryptoError>;
    fn rsa_public_valid(key: &RsaPublic) -> bool;
    fn rsa_sign(key: &RsaPrivate, hash: HashAlg, digest: &[u8], pad: RsaSignPad) -> Result<Vec<u8>, CryptoError>;
    fn rsa_verify(key: &RsaPublic, hash: HashAlg, digest: &[u8], sig: &[u8], pad: RsaSignPad) -> Result<bool, CryptoError>;
    fn rsa_oaep_encrypt(key: &RsaPublic, hash: HashAlg, label: &[u8], data: &[u8]) -> Result<Vec<u8>, CryptoError>;
    fn rsa_oaep_decrypt(key: &RsaPrivate, hash: HashAlg, label: &[u8], data: &[u8]) -> Result<Vec<u8>, CryptoError>;
}

/// La criptografia del sistema: CNG en Windows; `None` donde no la hay.
pub fn system_crypto() -> Option<&'static dyn SystemCrypto> {
    os::SYSTEM
}
