//! La puerta de lo que el sistema puede tener: CNG donde lo hay (Windows) y lo propio donde no.
//!
//! Se elige en cada llamada con [`system_crypto`]. Con CNG el producto usa CNG, como siempre; lo propio es para los
//! sistemas sin el. No esta propio el RSA privado (firmar y generar) ni RSA-OAEP: sin CNG dan `NotSupportedError`.
//!
//! Solo en las pruebas (`cfg(test)` o la funcion `pruebas`) la variable `SILLAR_CRIPTO` aparta CNG:
//! - `propio`: lo mismo que un sistema sin CNG;
//! - `parcial`: lo propio donde existe y CNG para lo que falta.

pub use sillar_sys::crypto::{Curve, EcPrivate};
use sillar_sys::crypto::{RsaPrivate, RsaPublic, RsaSignPad, SystemCrypto, system_crypto};

use crate::curvas::{privado, punto_valido, verificar_ecdsa_publico};
use crate::prim::Hmac;
use crate::prim::pbkdf2::derivar;
use crate::prim::sha1::Resumen;
use crate::rsa_nucleo::Publica;
use crate::{Error, Hash, op_err};

const SIN_RSA: Error = Error::NotSupported("RSA private key operations and RSA-OAEP are not supported on this system");

/// La criptografia del sistema, para lo que tambien esta propio.
fn sistema() -> Option<&'static dyn SystemCrypto> {
    #[cfg(any(test, feature = "pruebas"))]
    if apartado() != Apartado::Nada {
        return None;
    }
    system_crypto()
}

/// La criptografia del sistema, para lo que solo ella tiene.
fn solo_sistema() -> Result<&'static dyn SystemCrypto, Error> {
    #[cfg(any(test, feature = "pruebas"))]
    if apartado() == Apartado::Todo {
        return Err(SIN_RSA);
    }
    system_crypto().ok_or(SIN_RSA)
}

/// Si hay RSA privado y RSA-OAEP.
pub(crate) fn hay_rsa_privado() -> bool {
    solo_sistema().is_ok()
}

#[cfg(any(test, feature = "pruebas"))]
#[derive(Clone, Copy, PartialEq)]
enum Apartado {
    Nada,
    Parcial,
    Todo,
}

#[cfg(any(test, feature = "pruebas"))]
fn apartado() -> Apartado {
    static APARTADO: std::sync::LazyLock<Apartado> = std::sync::LazyLock::new(|| {
        let v = std::env::var("SILLAR_CRIPTO").unwrap_or_default();
        let a = match v.as_str() {
            "" => Apartado::Nada,
            "parcial" => Apartado::Parcial,
            "propio" => Apartado::Todo,
            _ => panic!("SILLAR_CRIPTO: {v:?} no es `propio` ni `parcial`"),
        };
        if a != Apartado::Nada {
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
    solo_sistema()?.rsa_generate(bits).map_err(op_err)
}

pub(crate) fn rsa_private_valid(key: &RsaPrivate) -> Result<bool, Error> {
    Ok(solo_sistema()?.rsa_private_valid(key))
}

pub(crate) fn rsa_private_roundtrip(key: &RsaPrivate) -> Result<RsaPrivate, Error> {
    solo_sistema()?.rsa_private_roundtrip(key).map_err(op_err)
}

pub(crate) fn rsa_sign(key: &RsaPrivate, h: Hash, digest: &[u8], pad: RsaSignPad) -> Result<Vec<u8>, Error> {
    solo_sistema()?.rsa_sign(key, h.sys(), digest, pad).map_err(op_err)
}

pub(crate) fn rsa_oaep_encrypt(key: &RsaPublic, h: Hash, label: &[u8], data: &[u8]) -> Result<Vec<u8>, Error> {
    solo_sistema()?.rsa_oaep_encrypt(key, h.sys(), label, data).map_err(op_err)
}

pub(crate) fn rsa_oaep_decrypt(key: &RsaPrivate, h: Hash, label: &[u8], data: &[u8]) -> Result<Vec<u8>, Error> {
    solo_sistema()?.rsa_oaep_decrypt(key, h.sys(), label, data).map_err(op_err)
}
