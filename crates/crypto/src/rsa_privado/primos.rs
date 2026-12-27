//! Generacion de claves RSA: primos probables al azar (FIPS 186-5, A.1.3) con Miller-Rabin (B.3.1) y exponente 65537.
//!
//! **Tiempo:** un candidato rechazado puede salir antes (no dice nada de los primos que quedan). Lo que se hace con el
//! primo aceptado, con `d` y con los parametros CRT no tiene ramas ni indices que dependan de ellos.

use std::hint::black_box;
use std::sync::LazyLock;

use sillar_sys::crypto::RsaPrivate;

use super::{Azar, a_bytes};
use crate::num;
use crate::num::secreto::{
    Mont, Num, cero_bit, dividir, dividir_pequeno, igual_bit, inverso_impar, mcd, menor_bit, mitad_si, producto, restar_si, resto_pequeno, sumar_si,
};
use crate::{Error, STOPPED, Secret, op_err};

/// Exponente publico de todo lo que se genera. Es primo.
const E: u64 = 65537;

/// Primos impares hasta 4096, para descartar candidatos antes de Miller-Rabin.
static PEQUENOS: LazyLock<Vec<u64>> =
    LazyLock::new(|| (3..4096u64).step_by(2).filter(|&n| (3..n).step_by(2).take_while(|d| d * d <= n).all(|d| !n.is_multiple_of(d))).collect());

/// Cuadrados que se hacen siempre tras la potencia en Miller-Rabin, sea cual sea `a` en `w - 1 = 2^a m`. Un primo al
/// azar pasa de aqui con probabilidad 2^-64; solo entonces se alarga el bucle.
const MIN_CUADRADOS: u64 = 64;

/// Rondas de Miller-Rabin, con margen sobre las que pide FIPS 186-5 (tabla B.1) para primos de 1024 bits o mas; por
/// debajo (claves de menos de 2048 bits, que la norma ya no admite) van mas.
fn rondas(bits: usize) -> usize {
    if bits >= 1024 { 16 } else { 40 }
}

/// Al azar de `n` palabras con `bits` bits como mucho.
fn al_azar(n: usize, bits: usize, azar: &mut Azar) -> Result<Num, Error> {
    let mut b = Secret(vec![0; bits.div_ceil(8)]);
    azar(&mut b.0)?;
    b.0[0] &= 0xff >> (8 * b.0.len() - bits);
    Num::de_bytes(n, &b.0).ok_or_else(|| op_err(()))
}

/// 1 si `x` tiene algun bit a uno en la posicion `desde` o por encima.
fn bits_desde(x: &[u64], desde: usize) -> u64 {
    let suma = x.iter().skip(desde / 64 + 1).fold(x.get(desde / 64).map_or(0, |w| w >> (desde % 64)), |t, &w| t | w);
    cero_bit(suma) ^ 1
}

/// Si hay que dejarlo ([`stoppable`](crate::stoppable)): error, y lo que hubiera a medias se borra al soltarse.
fn seguir(parar: &dyn Fn() -> bool) -> Result<(), Error> {
    if parar() { Err(Error::Operation(STOPPED)) } else { Ok(()) }
}

/// Miller-Rabin con bases al azar en `[2, w - 2]`, para `w` impar de `bits` bits. `parar` se mira en cada ronda.
fn probable_primo(w: &[u64], bits: usize, rondas: usize, azar: &mut Azar, parar: &dyn Fn() -> bool) -> Result<bool, Error> {
    let n = w.len();
    let md = Mont::nuevo(w).ok_or_else(|| op_err(()))?;
    let mut menos = Num::de(n, w);
    menos[0] &= !1;
    // `w - 1 = 2^a m` con `m` impar, contando sin saber donde acaban los ceros.
    let mut m = Num::de(n, &menos);
    let (mut a, mut sigue) = (0u64, 1u64);
    for _ in 0..64 * n {
        let par = sigue & (m[0] & 1 ^ 1);
        mitad_si(&mut m, 0, par);
        a += par;
        sigue = par;
    }
    let cuadrados = MIN_CUADRADOS.max(black_box(a));
    let uno = md.entrar(&Num::de(n, &[1]));
    let mut menos_uno = Num::de(n, w);
    restar_si(&mut menos_uno, &uno, 1);
    let dos = Num::de(n, &[2]);
    for _ in 0..rondas {
        seguir(parar)?;
        let mut base = None;
        for _ in 0..128 {
            let b = al_azar(n, bits, azar)?;
            if black_box((menor_bit(&b, &dos) ^ 1) & menor_bit(&b, &menos)) == 1 {
                base = Some(b);
                break;
            }
        }
        let base = base.ok_or_else(|| op_err(()))?;
        let mut z = md.potencia(&md.entrar(&base), &m);
        let mut pasa = igual_bit(&z, &uno) | igual_bit(&z, &menos_uno);
        let mut t = Num::cero(n);
        for j in 1..cuadrados {
            md.mul(&mut t, &z, &z);
            std::mem::swap(&mut z, &mut t);
            // Solo cuentan los `j < a`.
            pasa |= igual_bit(&z, &menos_uno) & (j.wrapping_sub(a) >> 63);
        }
        if black_box(pasa) != 1 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Un primo de `bits` bits, al menos `raiz(2) 2^(bits - 1)` y con `p - 1` coprimo con `e` (A.1.3, pasos 4 y 5).
fn primo(bits: usize, azar: &mut Azar, parar: &dyn Fn() -> bool) -> Result<Num, Error> {
    let n = bits.div_ceil(64);
    // La norma corta tras `5 nlen` candidatos; los que no llegan a la raiz de 2 no cuentan, pero tambien se acotan.
    let mut quedan = 10 * bits;
    for _ in 0..64 * bits {
        seguir(parar)?;
        let mut p = al_azar(n, bits, azar)?;
        p[0] |= 1;
        // `p >= raiz(2) 2^(bits - 1)` es `p^2 >= 2^(2 bits - 1)`: ese bit del cuadrado, a uno.
        if black_box(bits_desde(&producto(&p, &p), 2 * bits - 1)) != 1 {
            continue;
        }
        if quedan == 0 {
            break;
        }
        quedan -= 1;
        if PEQUENOS.iter().any(|&d| resto_pequeno(&p, d) == 0) || resto_pequeno(&p, E) == 1 {
            continue;
        }
        if probable_primo(&p, bits, rondas(bits), azar, parar)? {
            return Ok(p);
        }
    }
    Err(Error::Operation("The random source did not produce a prime"))
}

/// `e^-1 mod m`, con `m` coprimo con `e` (primo): `(1 + k m) / e`, con `k = -m^-1 mod e`. Vale para `m` par, como los de
/// `d`, `dp` y `dq`, y no depende de sus valores ni en tiempo.
fn inverso_de_e(m: &[u64]) -> Num {
    let r = resto_pequeno(m, E);
    // `m^-1 = r^(e - 2) mod e`, con `e - 2 = 2^16 - 1`.
    let inverso = (0..16).fold(1, |t, _| resto_pequeno(&[resto_pequeno(&[t * t], E) * r], E));
    let mut t = producto(m, &[E - inverso]);
    sumar_si(&mut t, &[1], 1);
    dividir_pequeno(&mut t, E);
    Num::de(m.len(), &t[..m.len()])
}

/// Si `|p - q| >= 2^desde`.
fn alejados(p: &[u64], q: &[u64], desde: usize) -> bool {
    let n = p.len();
    let (mut a, mut b) = (Num::de(n, p), Num::de(n, q));
    let prestamo = restar_si(&mut a, q, 1);
    restar_si(&mut b, p, 1);
    num::elegir(&mut a, &b, prestamo);
    black_box(bits_desde(&a, desde)) == 1
}

/// Genera una clave de `bits` bits (de 512 a 8192 en pasos de 64). Sus numeros salen con la longitud entera, como los de
/// CNG: `n` y `d` la del modulo, y `p`, `q`, `dp`, `dq` y `qi` la mitad. `parar` se mira por candidato y por ronda.
pub(super) fn generar(bits: u32, azar: &mut Azar, parar: &dyn Fn() -> bool) -> Result<RsaPrivate, Error> {
    if !(512..=crate::rsa::MAX_GENERATE_BITS).contains(&bits) || !bits.is_multiple_of(64) {
        return Err(Error::Operation("The modulus length is not supported"));
    }
    let (bits, mitad) = (bits as usize, bits as usize / 2);
    for _ in 0..8 {
        let p = primo(mitad, azar, parar)?;
        // A.1.3, 5.4: `|p - q| > 2^(mitad - 100)` (se pide un bit mas).
        let mut q = None;
        for _ in 0..8 {
            let otro = primo(mitad, azar, parar)?;
            if alejados(&p, &otro, mitad - 99) {
                q = Some(otro);
                break;
            }
        }
        let Some(q) = q else { continue };
        let k = p.len();
        let (mut p1, mut q1) = (Num::de(k, &p), Num::de(k, &q));
        p1[0] &= !1;
        q1[0] &= !1;
        // `d = e^-1 mod mcm(p - 1, q - 1)` (FIPS 186-5, A.1.1), y ha de ser mayor que `2^(nlen / 2)`.
        let (cociente, _) = dividir(&p1, &mcd(&p1, &q1));
        let d = inverso_de_e(&producto(&cociente, &q1));
        if black_box(bits_desde(&d, mitad)) != 1 {
            continue;
        }
        let md = Mont::nuevo(&p).ok_or_else(|| op_err(()))?;
        let qi = inverso_impar(&md.reducir(&q), &p).ok_or_else(|| op_err(()))?;
        let bytes = |v: &[u64], largo: usize| std::mem::take(&mut a_bytes(v, largo).0);
        let (lp, ln) = (mitad.div_ceil(8), bits / 8);
        return Ok(RsaPrivate {
            n: bytes(&producto(&p, &q), ln),
            e: vec![1, 0, 1],
            d: bytes(&d, ln),
            p: bytes(&p, lp),
            q: bytes(&q, lp),
            dp: bytes(&inverso_de_e(&p1), lp),
            dq: bytes(&inverso_de_e(&q1), lp),
            qi: bytes(&qi, lp),
        });
    }
    Err(Error::Operation("The random source did not produce a valid key"))
}

#[cfg(test)]
mod tests;
