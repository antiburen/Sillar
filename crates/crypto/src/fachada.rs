//! La puerta del cifrado: la unica por la que lo piden los demas crates (`cargo x comprobar`). CNG donde lo hay
//! (Windows) y lo propio donde no.
//!
//! Se elige en cada llamada con [`system_crypto`]. Con CNG el producto usa CNG, como siempre; lo propio es para los
//! sistemas sin el, y cubre todo lo que se pide por aqui.
//!
//! Un fallo del sistema nunca acaba en un valor fijo: los resumenes y HMAC-SHA-256, que valen lo mismo los haga
//! quien los haga, pasan entonces a lo propio ([`sha256`], [`hmac_sha256`]); lo demas, azar incluido, da error.
//!
//! Solo en las pruebas (`cfg(test)` o la funcion `pruebas`) la variable `SILLAR_CRIPTO` aparta CNG:
//! - `propio`: lo mismo que un sistema sin CNG;
//! - `parcial`: lo propio donde existe y CNG para lo que falta. Ya no falta nada: hoy es lo mismo que `propio`.

use sillar_sys::crypto::{CryptoError, HashAlg, RsaPrivate, RsaPublic, RsaSignPad, SystemCrypto, SystemGcm, system_crypto};
pub use sillar_sys::crypto::{Curve, EcPrivate};

use crate::aes;
use crate::curvas::{privado, punto_valido, verificar_ecdsa_publico};
use crate::prim::heredado::{Md5, rc4};
use crate::prim::pbkdf2::derivar;
use crate::prim::sha1::Resumen;
use crate::prim::{AesGcm, HashKind, Hmac, Sha256};
use crate::rsa_nucleo::Publica;
use crate::rsa_privado;
use crate::{Error, Hash, op_err};

/// La criptografia del sistema, si la hay y las pruebas no la apartan.
fn sistema() -> Option<&'static dyn SystemCrypto> {
    #[cfg(any(test, feature = "pruebas"))]
    if apartado() {
        return None;
    }
    system_crypto()
}

#[cfg(any(test, feature = "pruebas"))]
fn apartado() -> bool {
    static APARTADO: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        let v = std::env::var("SILLAR_CRIPTO").unwrap_or_default();
        let a = match v.as_str() {
            "" => false,
            "parcial" | "propio" => true,
            _ => panic!("SILLAR_CRIPTO: {v:?} no es `propio` ni `parcial`"),
        };
        if a {
            eprintln!("sillar-crypto: SILLAR_CRIPTO={v}");
        }
        a
    });
    *APARTADO
}

/// Resumen de las partes seguidas.
pub(crate) fn hash(h: Hash, parts: &[&[u8]]) -> Result<Vec<u8>, Error> {
    match sistema() {
        Some(s) => s.hash_parts(h.sys(), parts).map_err(|_| Error::Operation("The digest could not be computed")),
        None => {
            let mut r = Resumen::nuevo(h);
            parts.iter().for_each(|p| r.update(p));
            Ok(r.finish())
        }
    }
}

/// El resultado de 32 bytes del sistema; `propio` si el sistema falla, que da lo mismo.
fn o_propio(del_sistema: Option<Result<Vec<u8>, CryptoError>>, propio: impl FnOnce() -> [u8; 32]) -> [u8; 32] {
    del_sistema.and_then(Result::ok).and_then(|v| v.try_into().ok()).unwrap_or_else(propio)
}

/// SHA-256 de `data`. No falla.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    o_propio(sistema().map(|s| s.hash_parts(HashAlg::Sha256, &[data])), || Sha256::digest(data))
}

/// HMAC-SHA-256 de `data` con `key`. No falla.
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    o_propio(sistema().map(|s| s.hmac(HashAlg::Sha256, key, data)), || {
        let mut m = Hmac::new(HashKind::Sha256, key);
        m.update(data);
        let mut out = [0; 32];
        m.finish_en(&mut out);
        out
    })
}

/// MD5 de las partes seguidas. HEREDADO: solo para formatos que lo fijan (PDF).
pub fn md5(parts: &[&[u8]]) -> Result<[u8; 16], Error> {
    match sistema() {
        Some(s) => s.hash_parts(HashAlg::Md5, parts).map_err(op_err)?.try_into().map_err(op_err),
        None => {
            let mut m = Md5::new();
            parts.iter().for_each(|p| m.update(p));
            Ok(m.finish())
        }
    }
}

/// RC4. HEREDADO: solo para descifrar PDF (ISO 32000 7.6.2), con claves de 5 a 16 bytes. Cifrar y descifrar son lo
/// mismo.
pub fn rc4_pdf(key: &[u8], data: &[u8]) -> Result<Vec<u8>, Error> {
    match sistema() {
        Some(s) => s.rc4_legacy_pdf(key, data).map_err(op_err),
        None => rc4(key, data).ok_or_else(|| op_err(())),
    }
}

/// Una clave AES-GCM (128, 192 o 256 bits) preparada para muchas operaciones, con IV de 96 bits y etiqueta entera.
pub struct GcmKey(Gcm);

enum Gcm {
    Sistema(Box<dyn SystemGcm>),
    Propio(Box<AesGcm>),
}

impl GcmKey {
    pub fn new(key: &[u8]) -> Result<GcmKey, Error> {
        Ok(GcmKey(match sistema() {
            Some(s) => Gcm::Sistema(s.aes_gcm(key).map_err(op_err)?),
            None => Gcm::Propio(Box::new(AesGcm::new(key)?)),
        }))
    }

    /// El texto cifrado y la etiqueta.
    pub fn encrypt(&self, iv: &[u8; 12], aad: &[u8], data: &[u8]) -> Result<(Vec<u8>, [u8; 16]), Error> {
        match &self.0 {
            Gcm::Sistema(k) => k.encrypt(iv, aad, data).map_err(op_err),
            Gcm::Propio(k) => {
                let mut out = data.to_vec();
                let tag = k.seal(iv, aad, &mut out)?;
                Ok((out, tag))
            }
        }
    }

    /// El texto en claro; error, y nada descifrado, si la etiqueta no es la suya.
    pub fn decrypt(&self, iv: &[u8; 12], aad: &[u8], data: &[u8], tag: &[u8; 16]) -> Result<Vec<u8>, Error> {
        match &self.0 {
            Gcm::Sistema(k) => k.decrypt(iv, aad, data, tag).map_err(op_err),
            Gcm::Propio(k) => {
                let mut out = data.to_vec();
                if !k.open(iv, aad, &mut out, tag)? {
                    return Err(op_err(()));
                }
                Ok(out)
            }
        }
    }
}

/// Los tres AES-CBC toman una clave de 16, 24 o 32 bytes y un IV de 16.
fn iv_de_bloque(iv: &[u8]) -> Result<(), Error> {
    if iv.len() == 16 { Ok(()) } else { Err(op_err(())) }
}

/// AES-CBC con relleno PKCS #7.
pub fn aes_cbc_encrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, Error> {
    iv_de_bloque(iv)?;
    match sistema() {
        Some(s) => s.aes_cbc_encrypt(key, iv, data).map_err(op_err),
        None => aes::cbc_encrypt(key, iv, data),
    }
}

/// AES-CBC: descifra y quita el relleno PKCS #7. Un relleno malo es un error.
pub fn aes_cbc_decrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, Error> {
    iv_de_bloque(iv)?;
    match sistema() {
        Some(s) => s.aes_cbc_decrypt(key, iv, data).map_err(op_err),
        None => aes::cbc_decrypt(key, iv, data),
    }
}

/// AES-CBC sin relleno, con datos de longitud multiplo de 16: para formatos que fijan el suyo (PDF).
pub fn aes_cbc_raw(key: &[u8], iv: &[u8], data: &[u8], encrypt: bool) -> Result<Vec<u8>, Error> {
    iv_de_bloque(iv)?;
    match sistema() {
        Some(s) => s.aes_cbc_raw(key, iv, data, encrypt).map_err(op_err),
        None => aes::cbc_raw(key, iv, data, encrypt),
    }
}

/// Numeros al azar del sistema. Sin ellos hay error, nunca un sustituto.
pub fn random(buf: &mut [u8]) -> Result<(), Error> {
    sillar_sys::random::bytes(buf).map_err(op_err)
}

/// Un `u64` al azar del sistema.
pub fn random_u64() -> Result<u64, Error> {
    sillar_sys::random::u64().map_err(op_err)
}

pub(crate) fn hmac(h: Hash, key: &[u8], data: &[u8]) -> Result<Vec<u8>, Error> {
    match sistema() {
        Some(s) => s.hmac(h.sys(), key, data).map_err(op_err),
        None => {
            let mut m = Hmac::con(h, key);
            m.update(data);
            Ok(m.finish())
        }
    }
}

/// PBKDF2 que pregunta `stop` de vez en cuando; `false` si se dejo a medias (y `out` borrado).
pub(crate) fn pbkdf2(h: Hash, password: &[u8], salt: &[u8], iterations: u64, out: &mut [u8], stop: &dyn Fn() -> bool) -> Result<bool, Error> {
    match sistema() {
        Some(s) => s.pbkdf2_stoppable(h.sys(), password, salt, iterations, out, stop).map_err(op_err),
        None => derivar(h, password, salt, iterations, out, stop).ok_or_else(|| op_err(())),
    }
}

/// PBKDF2-HMAC-SHA-512 para lo que el propio programa guarda con una frase.
pub fn pbkdf2_sha512(password: &[u8], salt: &[u8], iterations: u64, out: &mut [u8]) -> Result<(), Error> {
    pbkdf2(Hash::Sha512, password, salt, iterations, out, &|| false).map(drop)
}

/// Genera una clave de la curva.
pub fn ec_generate(curve: Curve) -> Result<EcPrivate, Error> {
    match sistema() {
        Some(s) => s.ec_generate(curve).map_err(op_err),
        None => privado::generar(curve),
    }
}

/// El punto esta en la curva (y no es el infinito).
pub(crate) fn ec_public_valid(curve: Curve, x: &[u8], y: &[u8]) -> bool {
    match sistema() {
        Some(s) => s.ec_public_valid(curve, x, y),
        None => punto_valido(curve, x, y),
    }
}

/// Comprueba la clave privada `d` (del tamano de la curva) y calcula su punto.
pub fn ec_public_from_private(curve: Curve, d: &[u8]) -> Result<EcPrivate, Error> {
    match sistema() {
        Some(s) => s.ec_public_from_private(curve, d).map_err(op_err),
        None => privado::desde_privada(curve, d),
    }
}

/// Firma ECDSA `r || s` de un resumen ya calculado.
pub fn ecdsa_sign(curve: Curve, key: &EcPrivate, digest: &[u8]) -> Result<Vec<u8>, Error> {
    match sistema() {
        Some(s) => s.ecdsa_sign(curve, key, digest).map_err(op_err),
        None => privado::firmar_ecdsa(curve, key, digest),
    }
}

pub(crate) fn ecdsa_verify(curve: Curve, x: &[u8], y: &[u8], digest: &[u8], sig: &[u8]) -> Result<bool, Error> {
    match sistema() {
        Some(s) => s.ecdsa_verify(curve, x, y, digest, sig).map_err(op_err),
        None => Ok(verificar_ecdsa_publico(curve, x, y, digest, sig)),
    }
}

/// ECDH: la abscisa del punto compartido.
pub(crate) fn ecdh(curve: Curve, key: &EcPrivate, x: &[u8], y: &[u8]) -> Result<Vec<u8>, Error> {
    match sistema() {
        Some(s) => s.ecdh(curve, key, x, y).map_err(op_err),
        None => privado::ecdh(curve, key, x, y).map(|mut s| std::mem::take(&mut s.0)),
    }
}

pub(crate) fn rsa_public_valid(key: &RsaPublic) -> bool {
    match sistema() {
        Some(s) => s.rsa_public_valid(key),
        None => Publica::nueva(&key.n, &key.e).is_some(),
    }
}

/// Verifica una firma RSA del `digest` de la funcion `h`.
pub(crate) fn rsa_verify(key: &RsaPublic, h: Hash, digest: &[u8], sig: &[u8], pad: RsaSignPad) -> Result<bool, Error> {
    match sistema() {
        Some(s) => s.rsa_verify(key, h.sys(), digest, sig, pad).map_err(op_err),
        None => Ok(Publica::nueva(&key.n, &key.e).is_some_and(|k| match pad {
            RsaSignPad::Pkcs1 => k.verificar_pkcs1_publico(h, digest, sig),
            RsaSignPad::Pss { salt } => k.verificar_pss_publico(h, salt as usize, digest, sig),
        })),
    }
}

pub(crate) fn rsa_generate(bits: u32) -> Result<RsaPrivate, Error> {
    match sistema() {
        Some(s) => s.rsa_generate(bits).map_err(op_err),
        None => rsa_privado::generar(bits),
    }
}

/// Si la privada tiene una forma que se puede usar.
pub(crate) fn rsa_private_valid(key: &RsaPrivate) -> Result<bool, Error> {
    Ok(match sistema() {
        Some(s) => s.rsa_private_valid(key),
        None => rsa_privado::valida(key),
    })
}

/// La clave tal como quedaria guardada: con CNG, con los parametros CRT que recalcule; lo propio devuelve la misma si ya
/// son los que salen de `p`, `q` y `e`, y error si no.
pub(crate) fn rsa_private_roundtrip(key: &RsaPrivate) -> Result<RsaPrivate, Error> {
    match sistema() {
        Some(s) => s.rsa_private_roundtrip(key).map_err(op_err),
        None => rsa_privado::comprobada(key),
    }
}

pub(crate) fn rsa_sign(key: &RsaPrivate, h: Hash, digest: &[u8], pad: RsaSignPad) -> Result<Vec<u8>, Error> {
    match sistema() {
        Some(s) => s.rsa_sign(key, h.sys(), digest, pad).map_err(op_err),
        None => rsa_privado::firmar(key, h, digest, pad),
    }
}

pub(crate) fn rsa_oaep_encrypt(key: &RsaPublic, h: Hash, label: &[u8], data: &[u8]) -> Result<Vec<u8>, Error> {
    match sistema() {
        Some(s) => s.rsa_oaep_encrypt(key, h.sys(), label, data).map_err(op_err),
        None => rsa_privado::cifrar_oaep(key, h, label, data),
    }
}

pub(crate) fn rsa_oaep_decrypt(key: &RsaPrivate, h: Hash, label: &[u8], data: &[u8]) -> Result<Vec<u8>, Error> {
    match sistema() {
        Some(s) => s.rsa_oaep_decrypt(key, h.sys(), label, data).map_err(op_err),
        None => rsa_privado::descifrar_oaep(key, h, label, data),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        s.as_bytes().chunks(2).map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap()).collect()
    }

    /// Cada operacion de la puerta contra un vector publicado, la haga CNG o lo propio.
    #[test]
    pub(crate) fn la_puerta_da_los_vectores_de_las_normas() {
        // FIPS 180-4, ejemplo "abc"; RFC 4231, caso 2; RFC 1321, A.5.
        assert_eq!(sha256(b"abc").to_vec(), hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(mac.to_vec(), hex("5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"));
        assert_eq!(md5(&[b"a", b"", b"bc"]).unwrap().to_vec(), hex("900150983cd24fb0d6963f7d28e17f72"));
        // RFC 6229, claves de 40 y 128 bits, primeros 16 bytes del flujo.
        for (key, flujo) in [("0102030405", "b2396305f03dc027ccc3524a0a1118a8"), ("0102030405060708090a0b0c0d0e0f10", "9ac7cc9a609d1ef7b2932899cde41b97")] {
            assert_eq!(rc4_pdf(&hex(key), &[0; 16]).unwrap(), hex(flujo));
        }
        assert!(rc4_pdf(&[1; 4], b"x").is_err() && rc4_pdf(&[1; 17], b"x").is_err());
        // SP 800-38A, F.2.1 (CBC-AES128).
        let (key, iv) = (hex("2b7e151628aed2a6abf7158809cf4f3c"), hex("000102030405060708090a0b0c0d0e0f"));
        let claro = hex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
        let cifrado = hex("7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b2");
        assert_eq!(aes_cbc_raw(&key, &iv, &claro, true).unwrap(), cifrado);
        assert_eq!(aes_cbc_raw(&key, &iv, &cifrado, false).unwrap(), claro);
        let relleno = aes_cbc_encrypt(&key, &iv, &claro).unwrap();
        assert_eq!((relleno.len(), &relleno[..32]), (48, &cifrado[..]));
        assert_eq!(aes_cbc_decrypt(&key, &iv, &relleno).unwrap(), claro);
        assert!(aes_cbc_decrypt(&key, &iv, &cifrado).is_err(), "sin relleno bueno");
        assert!(aes_cbc_raw(&key, &iv, &claro[..15], true).is_err() && aes_cbc_raw(&key, &iv[..8], &claro, true).is_err());
        assert!(aes_cbc_raw(&key[..10], &iv, &claro, true).is_err() && aes_cbc_decrypt(&key, &iv, &[]).is_err());
    }

    /// Caso 4 de la especificacion de GCM (McGrew y Viega).
    #[test]
    pub(crate) fn la_puerta_cifra_y_autentica_con_gcm() {
        let k = GcmKey::new(&hex("feffe9928665731c6d6a8f9467308308")).unwrap();
        let iv: [u8; 12] = hex("cafebabefacedbaddecaf888").try_into().unwrap();
        let claro = hex("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39");
        let asociado = hex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
        let (cifrado, mut etiqueta) = k.encrypt(&iv, &asociado, &claro).unwrap();
        let esperado = hex("42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091");
        assert_eq!((&cifrado, etiqueta.to_vec()), (&esperado, hex("5bc94fbc3221a5db94fae95ae7121a47")));
        assert_eq!(k.decrypt(&iv, &asociado, &cifrado, &etiqueta).unwrap(), claro);
        etiqueta[15] ^= 1;
        assert!(k.decrypt(&iv, &asociado, &cifrado, &etiqueta).is_err());
        assert!(GcmKey::new(&[0; 15]).is_err());
    }

    /// El sistema que falla o contesta de otro tamano no deja un valor fijo: se calcula aqui.
    #[test]
    fn un_fallo_del_sistema_no_deja_un_valor_fijo() {
        let propio = || Sha256::digest(b"abc");
        for del_sistema in [None, Some(Err(CryptoError::UNAVAILABLE)), Some(Ok(vec![0; 16])), Some(Ok(vec![]))] {
            assert_eq!(o_propio(del_sistema, propio), propio());
        }
        assert_eq!(o_propio(Some(Ok(vec![7; 32])), propio), [7; 32]);
    }
}
