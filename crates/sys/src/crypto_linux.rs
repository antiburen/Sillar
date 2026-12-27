//! Criptografia en Linux: todavia solo la aleatoriedad del sistema. Todo lo demas contesta que no
//! esta; ningun resumen, cifrado ni comprobacion de firma se da por bueno.

use std::convert::Infallible;
use std::fmt;

/// Error de una llamada criptografica.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CryptoError(pub u32);

const UNAVAILABLE: CryptoError = CryptoError(u32::MAX);

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("operacion criptografica no disponible en este sistema")
    }
}

impl std::error::Error for CryptoError {}

/// Rellena `buf` con bytes aleatorios del generador del sistema (`getrandom`).
pub fn random_bytes(buf: &mut [u8]) -> Result<(), CryptoError> {
    sillar_sys_ffi::linux::random_bytes(buf).map_err(|_| UNAVAILABLE)
}

/// Un `u64` aleatorio criptograficamente seguro.
pub fn random_u64() -> Result<u64, CryptoError> {
    sillar_sys_ffi::linux::random_u64().map_err(|_| UNAVAILABLE)
}

/// Algoritmos de resumen.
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

/// Resumen incremental: no se puede crear ninguno.
pub struct Hasher(Infallible);

impl Hasher {
    pub fn new(_alg: HashAlg) -> Result<Hasher, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn algorithm(&self) -> HashAlg {
        match self.0 {}
    }

    pub fn update(&mut self, _data: &[u8]) {
        match self.0 {}
    }

    pub fn finish(self) -> Result<Vec<u8>, CryptoError> {
        match self.0 {}
    }
}

pub fn hash(_alg: HashAlg, _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
    Err(UNAVAILABLE)
}

pub fn sha256(_data: &[u8]) -> Result<[u8; 32], CryptoError> {
    Err(UNAVAILABLE)
}

pub fn protect(_plain: &[u8], _entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
    Err(UNAVAILABLE)
}

pub fn unprotect(_data: &[u8], _entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
    Err(UNAVAILABLE)
}

pub mod keys {
    use super::{CryptoError, HashAlg, Infallible, UNAVAILABLE};

    /// Sobrescribe `buf` con ceros de forma que el compilador no lo elimine.
    pub fn wipe(buf: &mut [u8]) {
        buf.fill(0);
        std::hint::black_box(buf);
    }

    pub struct AesEcb(Infallible);

    impl AesEcb {
        pub fn new(_key: &[u8]) -> Result<AesEcb, CryptoError> {
            Err(UNAVAILABLE)
        }
        pub fn encrypt(&self, _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
            match self.0 {}
        }
        pub fn decrypt(&self, _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
            match self.0 {}
        }
    }

    pub struct AesGcmKey(Infallible);

    impl AesGcmKey {
        pub fn new(_key: &[u8]) -> Result<AesGcmKey, CryptoError> {
            Err(UNAVAILABLE)
        }
        pub fn encrypt(&self, _iv: &[u8], _aad: &[u8], _data: &[u8]) -> Result<(Vec<u8>, [u8; 16]), CryptoError> {
            match self.0 {}
        }
        pub fn decrypt(&self, _iv: &[u8], _aad: &[u8], _data: &[u8], _tag: &[u8; 16]) -> Result<Vec<u8>, CryptoError> {
            match self.0 {}
        }
    }

    pub fn aes_cbc_encrypt(_key: &[u8], _iv: &[u8], _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn aes_cbc_decrypt(_key: &[u8], _iv: &[u8], _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn aes_cbc_raw(_key: &[u8], _iv: &[u8], _data: &[u8], _encrypt: bool) -> Result<Vec<u8>, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn rc4_legacy_pdf(_key: &[u8], _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn aes_gcm_encrypt(_key: &[u8], _iv: &[u8], _aad: &[u8], _data: &[u8]) -> Result<(Vec<u8>, [u8; 16]), CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn aes_gcm_decrypt(_key: &[u8], _iv: &[u8], _aad: &[u8], _data: &[u8], _tag: &[u8; 16]) -> Result<Vec<u8>, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn hmac(_alg: HashAlg, _key: &[u8], _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn pbkdf2(_alg: HashAlg, _password: &[u8], _salt: &[u8], _iterations: u64, _out: &mut [u8]) -> Result<(), CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn pbkdf2_stoppable(
        _alg: HashAlg,
        _password: &[u8],
        _salt: &[u8],
        _iterations: u64,
        _out: &mut [u8],
        _stop: &dyn Fn() -> bool,
    ) -> Result<bool, CryptoError> {
        Err(UNAVAILABLE)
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

    pub fn ec_generate(_curve: Curve) -> Result<EcPrivate, CryptoError> {
        Err(UNAVAILABLE)
    }

    /// Ninguna clave se da por buena.
    pub fn ec_public_valid(_curve: Curve, _x: &[u8], _y: &[u8]) -> bool {
        false
    }

    pub fn ec_public_from_private(_curve: Curve, _d: &[u8]) -> Result<EcPrivate, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn ecdsa_sign(_curve: Curve, _key: &EcPrivate, _digest: &[u8]) -> Result<Vec<u8>, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn ecdsa_verify(_curve: Curve, _x: &[u8], _y: &[u8], _digest: &[u8], _sig: &[u8]) -> Result<bool, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn ecdh(_curve: Curve, _key: &EcPrivate, _px: &[u8], _py: &[u8]) -> Result<Vec<u8>, CryptoError> {
        Err(UNAVAILABLE)
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct RsaPublic {
        pub n: Vec<u8>,
        pub e: Vec<u8>,
    }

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

    #[derive(Clone, Copy, Debug)]
    pub enum RsaSignPad {
        Pkcs1,
        Pss { salt: u32 },
    }

    pub fn rsa_generate(_bits: u32) -> Result<RsaPrivate, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn rsa_private_valid(_key: &RsaPrivate) -> bool {
        false
    }

    pub fn rsa_private_roundtrip(_key: &RsaPrivate) -> Result<RsaPrivate, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn rsa_public_valid(_key: &RsaPublic) -> bool {
        false
    }

    pub fn rsa_sign(_key: &RsaPrivate, _hash: HashAlg, _digest: &[u8], _pad: RsaSignPad) -> Result<Vec<u8>, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn rsa_verify(_key: &RsaPublic, _hash: HashAlg, _digest: &[u8], _sig: &[u8], _pad: RsaSignPad) -> Result<bool, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn rsa_oaep_encrypt(_key: &RsaPublic, _hash: HashAlg, _label: &[u8], _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
        Err(UNAVAILABLE)
    }

    pub fn rsa_oaep_decrypt(_key: &RsaPrivate, _hash: HashAlg, _label: &[u8], _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
        Err(UNAVAILABLE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_randomness_is_here() {
        assert_ne!(random_u64().unwrap(), random_u64().unwrap());
        assert!(hash(HashAlg::Sha256, b"x").is_err() && Hasher::new(HashAlg::Sha1).is_err());
        assert!(protect(b"x", b"").is_err() && unprotect(b"x", b"").is_err());
        assert!(keys::ecdsa_verify(keys::Curve::P256, &[], &[], &[], &[]).is_err());
        let public = keys::RsaPublic { n: vec![1], e: vec![1] };
        assert!(!keys::rsa_public_valid(&public));
    }
}
