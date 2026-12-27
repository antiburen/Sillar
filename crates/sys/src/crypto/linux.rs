//! Linux: no hay criptografia del sistema que se use ([`SYSTEM`] es `None`; la propia es la de `sillar-crypto`) ni
//! todavia donde sellar los secretos del perfil: [`protect`] y [`unprotect`] contestan que no estan, y quien los pide
//! no guarda nada antes que guardarlo en claro.

use super::{CryptoError, SystemCrypto};

pub(super) const SYSTEM: Option<&dyn SystemCrypto> = None;

pub fn protect(_plain: &[u8], _entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
    Err(CryptoError::UNAVAILABLE)
}

pub fn unprotect(_data: &[u8], _entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
    Err(CryptoError::UNAVAILABLE)
}

#[cfg(test)]
mod tests {
    use super::super::{random_u64, system_crypto};
    use super::*;

    #[test]
    fn only_randomness_is_here() {
        assert_ne!(random_u64().unwrap(), random_u64().unwrap());
        assert!(system_crypto().is_none());
        assert!(protect(b"x", b"").is_err() && unprotect(b"x", b"").is_err());
    }
}
