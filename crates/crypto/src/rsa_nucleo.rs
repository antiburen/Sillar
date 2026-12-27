//! Operacion publica de RSA y comprobacion de firmas (RFC 8017): RSAVP1 (5.2.2), RSASSA-PKCS1-v1_5 (8.2.2) y
//! RSASSA-PSS (8.1.2, con EMSA-PSS-VERIFY de 9.1.2 y MGF1 de B.2.1). Clave, resumen y firma son publicos. Lo que toca la
//! privada esta en [`rsa_privado`](crate::rsa_privado).

use crate::Hash;
use crate::num::{self, Modulo};
use crate::prim::{HashKind, Hasher};

/// Menor y mayor modulo, en bits (lo que se importa por WebCrypto: desde el minimo de CNG hasta 16384, como Chrome).
pub const MIN_BITS: usize = 512;
pub const MAX_BITS: usize = 16384;
/// Mayor exponente publico, en bytes: acota el trabajo de una verificacion.
pub const MAX_EXPONENTE: usize = 8;

pub struct Publica {
    m: Modulo<Vec<u64>>,
    /// Sin ceros a la izquierda.
    e: Vec<u8>,
    bits: usize,
}

fn sin_ceros(b: &[u8]) -> &[u8] {
    &b[b.iter().position(|&x| x != 0).unwrap_or(b.len())..]
}

/// Resumen de la concatenacion de `partes`. SHA-1 propio aun no hay: va por el de [`Hash`].
fn resumir(h: Hash, partes: &[&[u8]]) -> Option<Vec<u8>> {
    let clase = match h {
        Hash::Sha1 => return h.digest(&partes.concat()).ok(),
        Hash::Sha256 => HashKind::Sha256,
        Hash::Sha384 => HashKind::Sha384,
        Hash::Sha512 => HashKind::Sha512,
    };
    let mut r = Hasher::new(clase);
    for p in partes {
        r.update(p);
    }
    Some(r.finish())
}

/// El `DigestInfo` DER que precede al resumen en EMSA-PKCS1-v1_5 (RFC 8017, 9.2, nota 1).
fn prefijo(h: Hash) -> &'static [u8] {
    match h {
        Hash::Sha1 => &[0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2b, 0x0e, 0x03, 0x02, 0x1a, 0x05, 0x00, 0x04, 0x14],
        Hash::Sha256 => &[0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00, 0x04, 0x20],
        Hash::Sha384 => &[0x30, 0x41, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02, 0x05, 0x00, 0x04, 0x30],
        Hash::Sha512 => &[0x30, 0x51, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03, 0x05, 0x00, 0x04, 0x40],
    }
}

/// EMSA-PKCS1-v1_5 (RFC 8017, 9.2) del `resumen` en `largo` bytes; `None` si el resumen no mide lo que los de `h` o no
/// quedan al menos ocho bytes 0xff de relleno. La comparten verificar y firmar.
pub fn codificar_pkcs1(h: Hash, resumen: &[u8], largo: usize) -> Option<Vec<u8>> {
    let t = prefijo(h).len() + resumen.len();
    if resumen.len() != h.len() || largo < t + 11 {
        return None;
    }
    let mut em = vec![0xffu8; largo];
    em[0] = 0;
    em[1] = 1;
    let inicio = largo - t;
    em[inicio - 1] = 0;
    em[inicio..inicio + prefijo(h).len()].copy_from_slice(prefijo(h));
    em[inicio + prefijo(h).len()..].copy_from_slice(resumen);
    Some(em)
}

impl Publica {
    /// `n` y `e` big-endian. `None` si el modulo no es impar de [`MIN_BITS`] a [`MAX_BITS`] bits o el exponente no es
    /// impar, mayor que 1 y de como mucho [`MAX_EXPONENTE`] bytes.
    pub fn nueva(n: &[u8], e: &[u8]) -> Option<Publica> {
        let (n, e) = (sin_ceros(n), sin_ceros(e));
        if n.len() > MAX_BITS / 8 || e.len() > MAX_EXPONENTE || e == [1] || e.last().is_none_or(|b| b & 1 == 0) {
            return None;
        }
        let bits = n.len() * 8 - n.first()?.leading_zeros() as usize;
        if bits < MIN_BITS {
            return None;
        }
        let mut palabras = vec![0u64; n.len().div_ceil(8)];
        num::de_bytes(&mut palabras, n);
        // Rechaza el modulo par. Con `n >= 2^511` y `e < 2^64`, `e < n` siempre.
        Some(Publica { m: Modulo::nuevo(palabras)?, e: e.to_vec(), bits })
    }

    /// Longitud del modulo en bytes.
    fn k(&self) -> usize {
        self.bits.div_ceil(8)
    }

    /// RSAVP1: `firma^e mod n` en `k` bytes. `None` si la firma no mide `k` o no es menor que `n`.
    fn rsavp1(&self, firma: &[u8]) -> Option<Vec<u8>> {
        if firma.len() != self.k() {
            return None;
        }
        let mut s = self.m.cero();
        if !num::de_bytes(&mut s, firma) || !num::menor(&s, self.m.m()) {
            return None;
        }
        let r = self.m.salir(&self.m.potencia_exp_publico(&self.m.entrar(&s), &self.e));
        let mut out = vec![0u8; self.k()];
        num::a_bytes(&r, &mut out);
        Some(out)
    }

    /// RSASSA-PKCS1-v1_5: se codifica lo esperado y se compara entero (no se analiza lo recibido).
    pub fn verificar_pkcs1_publico(&self, h: Hash, resumen: &[u8], firma: &[u8]) -> bool {
        let Some(em) = self.rsavp1(firma) else { return false };
        codificar_pkcs1(h, resumen, em.len()).is_some_and(|esperado| em == esperado)
    }

    /// RSASSA-PSS con MGF1 del mismo resumen y sal de `sal` bytes exactos.
    pub fn verificar_pss_publico(&self, h: Hash, sal: usize, resumen: &[u8], firma: &[u8]) -> bool {
        let hl = h.len();
        if resumen.len() != hl {
            return false;
        }
        let Some(completo) = self.rsavp1(firma) else { return false };
        // `emBits = modBits - 1`: si el modulo tiene 8j + 1 bits, EM es un byte mas corto que el y ese byte va a cero.
        let em_bits = self.bits - 1;
        let em_len = em_bits.div_ceil(8);
        let (delante, em) = completo.split_at(completo.len() - em_len);
        if delante.iter().any(|&x| x != 0) || em_len < hl + 2 || sal > em_len - hl - 2 || em[em_len - 1] != 0xbc {
            return false;
        }
        let (tapado, resto) = em.split_at(em_len - hl - 1);
        let h2 = &resto[..hl];
        let mascara_alta = 0xffu8 >> (8 * em_len - em_bits);
        if tapado[0] & !mascara_alta != 0 {
            return false;
        }
        let mut db = Vec::with_capacity(tapado.len() + hl);
        let mut contador = 0u32;
        while db.len() < tapado.len() {
            let Some(trozo) = resumir(h, &[h2, &contador.to_be_bytes()]) else { return false };
            db.extend_from_slice(&trozo);
            contador += 1;
        }
        db.truncate(tapado.len());
        for (d, t) in db.iter_mut().zip(tapado) {
            *d ^= t;
        }
        db[0] &= mascara_alta;
        let ceros = db.len() - sal - 1;
        if db[..ceros].iter().any(|&x| x != 0) || db[ceros] != 1 {
            return false;
        }
        resumir(h, &[&[0; 8], resumen, &db[ceros + 1..]]).is_some_and(|esperado| esperado == h2)
    }
}

#[cfg(test)]
mod tests;
