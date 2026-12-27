//! Linux: no hay criptografia del sistema que se use ([`SYSTEM`] es `None`; la propia es la de `sillar-crypto`). Lo de
//! abajo es lo que `cache`, `opfs`, `pdf` y `host-sw` aun llaman suelto: contesta que no esta hasta que entren por
//! `sillar-crypto`, y entonces se va.

use std::convert::Infallible;

use super::{CryptoError, HashAlg, SystemCrypto};

pub(super) const SYSTEM: Option<&dyn SystemCrypto> = None;

/// Resumen incremental: no se puede crear ninguno.
pub struct Hasher(Infallible);

impl Hasher {
    pub fn new(_alg: HashAlg) -> Result<Hasher, CryptoError> {
        Err(CryptoError::UNAVAILABLE)
    }

    pub fn update(&mut self, _data: &[u8]) {
        match self.0 {}
    }

    pub fn finish(self) -> Result<Vec<u8>, CryptoError> {
        match self.0 {}
    }
}

pub fn hash(_alg: HashAlg, _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
    Err(CryptoError::UNAVAILABLE)
}

pub fn sha256(_data: &[u8]) -> Result<[u8; 32], CryptoError> {
    Err(CryptoError::UNAVAILABLE)
}

pub fn protect(_plain: &[u8], _entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
    Err(CryptoError::UNAVAILABLE)
}

pub fn unprotect(_data: &[u8], _entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
    Err(CryptoError::UNAVAILABLE)
}

pub mod keys {
    use super::{CryptoError, HashAlg, Infallible};

    pub struct AesGcmKey(Infallible);

    impl AesGcmKey {
        pub fn new(_key: &[u8]) -> Result<AesGcmKey, CryptoError> {
            Err(CryptoError::UNAVAILABLE)
        }
        pub fn encrypt(&self, _iv: &[u8], _aad: &[u8], _data: &[u8]) -> Result<(Vec<u8>, [u8; 16]), CryptoError> {
            match self.0 {}
        }
        pub fn decrypt(&self, _iv: &[u8], _aad: &[u8], _data: &[u8], _tag: &[u8; 16]) -> Result<Vec<u8>, CryptoError> {
            match self.0 {}
        }
    }

    pub fn aes_cbc_encrypt(_key: &[u8], _iv: &[u8], _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
        Err(CryptoError::UNAVAILABLE)
    }

    pub fn aes_cbc_decrypt(_key: &[u8], _iv: &[u8], _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
        Err(CryptoError::UNAVAILABLE)
    }

    pub fn aes_cbc_raw(_key: &[u8], _iv: &[u8], _data: &[u8], _encrypt: bool) -> Result<Vec<u8>, CryptoError> {
        Err(CryptoError::UNAVAILABLE)
    }

    pub fn rc4_legacy_pdf(_key: &[u8], _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
        Err(CryptoError::UNAVAILABLE)
    }

    pub fn hmac(_alg: HashAlg, _key: &[u8], _data: &[u8]) -> Result<Vec<u8>, CryptoError> {
        Err(CryptoError::UNAVAILABLE)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{random_u64, system_crypto};
    use super::*;

    #[test]
    fn only_randomness_is_here() {
        assert_ne!(random_u64().unwrap(), random_u64().unwrap());
        assert!(system_crypto().is_none());
        assert!(hash(HashAlg::Sha256, b"x").is_err() && Hasher::new(HashAlg::Sha1).is_err());
        assert!(protect(b"x", b"").is_err() && unprotect(b"x", b"").is_err());
        assert!(keys::hmac(HashAlg::Sha256, b"k", b"x").is_err() && keys::AesGcmKey::new(&[0; 16]).is_err());
    }
}
