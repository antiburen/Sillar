//! Lo comun de los almacenes del perfil: con que se sella lo que guardan ([`Cipher`]), los borrados
//! que el sistema no deja hacer ([`erase`]) y el formato de listas ([`tlv`]).
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use std::path::Path;

pub mod erase;
pub mod tlv;

/// CRC-32 (IEEE) de la lista de borrados, que es pequena: sin tabla.
fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |c, &b| (0..8).fold(c ^ u32::from(b), |c, _| (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())))
}

/// Cifrado del contenido (DPAPI en el navegador).
pub trait Cipher: Send + Sync {
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>>;
    fn open(&self, sealed: &[u8]) -> Option<Vec<u8>>;
    /// Apunta que lo de `path` (`data`, su principio) no se ha descifrado; `true` si ya se da por
    /// perdido y hay que tratarlo como estropeado. La usan los almacenes de los sitios.
    fn lost(&self, _path: &Path, _data: &[u8]) -> bool {
        false
    }
    /// Lo de `path` se ha leido, o se borra: se olvida la cuenta de [`Cipher::lost`].
    fn found(&self, _path: &Path) {}
}

#[cfg(test)]
mod tests {
    #[test]
    fn el_crc_de_siempre() {
        assert_eq!(super::crc32(b"123456789"), 0xcbf4_3926);
    }
}
