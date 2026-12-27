//! WebCrypto (`crypto.subtle`) sin JavaScript: algoritmos registrados y normalizacion, claves con
//! sus usos y su `extractable`, formatos (raw, SPKI, PKCS #8 y JWK) y las operaciones de la
//! especificacion de W3C con sus errores exactos.
//!
//! Este crate es la puerta a la criptografia. Los resumenes, HMAC, PBKDF2, las curvas y RSA pasan por la
//! [`fachada`]: CNG donde el sistema lo tiene (Windows) y lo propio donde no. AES (con sus modos), HKDF,
//! Ed25519 y X25519 son siempre propios. `prim` y `x509` son la base de TLS: primitivas y certificados X.509 con las
//! comprobaciones de la hoja de Chrome.
//! `keccak` (SHA-3 y SHAKE) y `mlkem` (ML-KEM-768) son propios y sirven al TLS poscuantico. Los
//! formatos llegan de la pagina o del servidor: se leen sin panicos, sin recursion sin limite y con
//! tamanos acotados. El material secreto se sobrescribe al soltarse.
#![doc(test(attr(forbid(unsafe_code))))]
#![forbid(unsafe_code)]

mod aes;
pub mod alg;
#[cfg(test)]
mod azar_tests;
#[cfg(test)]
mod borrado_tests;
// Aritmetica propia de clave publica (`num`, `curvas`, `rsa_nucleo`, `rsa_privado`): verificar firmas; en las curvas,
// generar, ECDH y firmar; en RSA, generar, firmar y OAEP. La `fachada` la usa donde no hay CNG.
mod curvas;
pub mod der;
mod ec;
mod ecpoint;
mod ed25519;
pub mod eddsa;
pub mod fachada;
mod hmac;
pub mod jwk;
pub mod keccak;
mod key;
pub mod mlkem;
mod num;
mod okp;
mod ops;
mod pkix;
pub mod prim;
#[cfg(all(test, windows))]
mod propio_tests;
mod rsa;
mod rsa_nucleo;
mod rsa_privado;
pub mod seal;
mod store;
/// El lector de vectores de la suite externa, para las pruebas de dentro.
#[cfg(test)]
#[path = "../tests/comun/vectores.rs"]
mod vectores;
pub mod x509;

pub use alg::{Alg, Member, Normalized, Op, Ty, Value, dictionary};
pub use hmac::{MAX_HMAC_BITS, MAX_PBKDF2_BYTES, MAX_PBKDF2_WORK, STOPPED, stoppable};
pub use jwk::Jwk;
pub use key::{AlgValue, Key, KeyAlgorithm, KeyType, Usage, Usages};
pub use ops::{
    Format, Generated, KeyData, MAX_KEY_DATA, check_params, decrypt, derive_bits, derive_key, digest, encrypt, export_key, generate_key, import_key,
    key_length, sign, unwrap_key, verify, wrap_key,
};
pub use rsa::MAX_GENERATE_BITS;

use sillar_sys::crypto::HashAlg;

/// Errores de la especificacion (el nombre de la `DOMException`, o `TypeError`) con un mensaje.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    NotSupported(&'static str),
    Syntax(&'static str),
    InvalidAccess(&'static str),
    Data(&'static str),
    Operation(&'static str),
    Type(&'static str),
}

impl Error {
    /// Nombre de la `DOMException` (`None` para `TypeError`).
    pub fn dom_name(&self) -> Option<&'static str> {
        Some(match self {
            Error::NotSupported(_) => "NotSupportedError",
            Error::Syntax(_) => "SyntaxError",
            Error::InvalidAccess(_) => "InvalidAccessError",
            Error::Data(_) => "DataError",
            Error::Operation(_) => "OperationError",
            Error::Type(_) => return None,
        })
    }

    pub fn message(&self) -> &'static str {
        match self {
            Error::NotSupported(m) | Error::Syntax(m) | Error::InvalidAccess(m) | Error::Data(m) | Error::Operation(m) | Error::Type(m) => m,
        }
    }
}

/// Funciones de resumen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    pub fn name(self) -> &'static str {
        match self {
            Hash::Sha1 => "SHA-1",
            Hash::Sha256 => "SHA-256",
            Hash::Sha384 => "SHA-384",
            Hash::Sha512 => "SHA-512",
        }
    }

    pub(crate) fn sys(self) -> HashAlg {
        match self {
            Hash::Sha1 => HashAlg::Sha1,
            Hash::Sha256 => HashAlg::Sha256,
            Hash::Sha384 => HashAlg::Sha384,
            Hash::Sha512 => HashAlg::Sha512,
        }
    }

    pub(crate) fn len(self) -> usize {
        self.sys().output_len()
    }

    /// La funcion de SHA-2 que es; `None` para SHA-1.
    pub(crate) fn clase(self) -> Option<prim::HashKind> {
        match self {
            Hash::Sha1 => None,
            Hash::Sha256 => Some(prim::HashKind::Sha256),
            Hash::Sha384 => Some(prim::HashKind::Sha384),
            Hash::Sha512 => Some(prim::HashKind::Sha512),
        }
    }

    /// Bloque de la funcion en bits (longitud por defecto de las claves HMAC).
    pub(crate) fn block_bits(self) -> u32 {
        match self {
            Hash::Sha1 | Hash::Sha256 => 512,
            Hash::Sha384 | Hash::Sha512 => 1024,
        }
    }

    /// Resumen de `data`.
    pub fn digest(self, data: &[u8]) -> Result<Vec<u8>, Error> {
        fachada::hash(self, &[data])
    }
}

impl From<prim::HashKind> for Hash {
    fn from(k: prim::HashKind) -> Hash {
        match k {
            prim::HashKind::Sha256 => Hash::Sha256,
            prim::HashKind::Sha384 => Hash::Sha384,
            prim::HashKind::Sha512 => Hash::Sha512,
        }
    }
}

pub(crate) use sillar_sys::memory::wipe_words;

/// Sobrescribe un buffer con ceros sin que el compilador lo elimine.
pub fn wipe(buf: &mut [u8]) {
    sillar_sys::memory::wipe(buf);
}

/// Sobrescribe palabras secretas con ceros, con escrituras volatiles.
pub(crate) fn wipe_u64(buf: &mut [u64]) {
    sillar_sys::memory::wipe_words(buf);
}

/// Bytes secretos que se borran al soltarse.
pub(crate) struct Secret(pub Vec<u8>);

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Compara en tiempo constante (respecto al contenido) dos cadenas de la misma longitud.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut d = 0u8;
    for (x, y) in a.iter().zip(b) {
        d |= x ^ y;
    }
    std::hint::black_box(d) == 0
}

/// Fallo del sistema al operar: siempre `OperationError`.
pub(crate) fn op_err<E>(_: E) -> Error {
    Error::Operation("The operation failed for an operation-specific reason")
}
