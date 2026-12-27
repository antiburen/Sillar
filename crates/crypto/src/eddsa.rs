//! Ed25519 (RFC 8032) fuera de WebCrypto: para lo que firma y verifica el propio programa. La
//! semilla son los 32 bytes de la clave privada de la norma.

use crate::{Error, ed25519};

/// La clave publica de `seed`.
pub fn public_key(seed: &[u8; 32]) -> Result<[u8; 32], Error> {
    ed25519::public_key(seed)
}

/// Firma `msg`. La clave publica se calcula aqui: firmar con la de otra semilla delata la privada.
pub fn sign(seed: &[u8; 32], msg: &[u8]) -> Result<[u8; 64], Error> {
    let public = ed25519::public_key(seed)?;
    ed25519::sign(seed, &public, msg)
}

/// Verificacion estricta: `S < L`, codificaciones canonicas, sin puntos de orden pequeno y sin
/// cofactor.
pub fn verify(public: &[u8; 32], msg: &[u8], signature: &[u8; 64]) -> bool {
    ed25519::verify(public, msg, signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex<const N: usize>(s: &str) -> [u8; N] {
        std::array::from_fn(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
    }

    /// RFC 8032, 7.1, TEST 2.
    #[test]
    fn el_vector_de_la_norma() {
        let seed = hex("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb");
        let public = hex("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c");
        let signature = hex("92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00");
        assert_eq!(public_key(&seed).unwrap(), public);
        assert_eq!(sign(&seed, &[0x72]).unwrap(), signature);
        assert!(verify(&public, &[0x72], &signature));
        assert!(!verify(&public, &[0x73], &signature));
    }
}
