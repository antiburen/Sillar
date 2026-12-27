//! Enteros de longitud fija para lo que toca la privada de RSA. Cada uno vive en una caja de memoria dinamica del tamano
//! justo (no crece ni se realoja), se opera en su sitio y se borra al soltarse.
//!
//! **Tiempo:** sin ramas, indices, `/` ni `%` que dependan de los valores. Los bucles dependen solo de las longitudes en
//! palabras, que son publicas (las de `n`, `p` y `q`).

use std::ops::{Deref, DerefMut};

use super::{cios, elegir};
use crate::wipe_u64;

/// Un entero de longitud fija, palabras de 64 bits, la menos significativa primero.
pub(crate) struct Num(Box<[u64]>);

impl Num {
    pub(crate) fn cero(n: usize) -> Num {
        Num(vec![0; n].into_boxed_slice())
    }

    /// `n` palabras con `v` (a lo sumo `n`) en las bajas.
    pub(crate) fn de(n: usize, v: &[u64]) -> Num {
        let mut r = Num::cero(n);
        r[..v.len()].copy_from_slice(v);
        r
    }

    /// Lee un entero big-endian. `None` si no cabe en `n` palabras (se sabe que no cabe, no por cuanto).
    pub(crate) fn de_bytes(n: usize, b: &[u8]) -> Option<Num> {
        let mut r = Num::cero(n);
        super::de_bytes(&mut r, b).then_some(r)
    }

    pub(crate) fn borrar(&mut self) {
        wipe_u64(&mut self.0);
    }
}

impl Deref for Num {
    type Target = [u64];
    fn deref(&self) -> &[u64] {
        &self.0
    }
}

impl DerefMut for Num {
    fn deref_mut(&mut self) -> &mut [u64] {
        &mut self.0
    }
}

impl Drop for Num {
    fn drop(&mut self) {
        self.borrar();
    }
}

/// 1 si `a < b`, 0 si no (misma longitud).
pub(crate) fn menor_bit(a: &[u64], b: &[u64]) -> u64 {
    debug_assert_eq!(a.len(), b.len());
    let mut p = 0u64;
    for (&x, &y) in a.iter().zip(b) {
        let (d, p1) = x.overflowing_sub(y);
        let (_, p2) = d.overflowing_sub(p);
        p = u64::from(p1) | u64::from(p2);
    }
    p
}

/// 1 si `x` es cero.
pub(crate) fn cero_bit(x: u64) -> u64 {
    1 ^ ((x | x.wrapping_neg()) >> 63)
}

/// 1 si `a == b` (misma longitud).
pub(crate) fn igual_bit(a: &[u64], b: &[u64]) -> u64 {
    debug_assert_eq!(a.len(), b.len());
    cero_bit(a.iter().zip(b).fold(0, |t, (&x, &y)| t | (x ^ y)))
}

fn mascara(bit: u64) -> u64 {
    debug_assert!(bit <= 1);
    std::hint::black_box(bit).wrapping_neg()
}

/// `a -= b` si `bit` es 1; devuelve el prestamo.
pub(crate) fn restar_si(a: &mut [u64], b: &[u64], bit: u64) -> u64 {
    debug_assert_eq!(a.len(), b.len());
    let m = mascara(bit);
    let mut p = 0u64;
    for (x, &y) in a.iter_mut().zip(b) {
        let (d, p1) = x.overflowing_sub(y & m);
        let (d, p2) = d.overflowing_sub(p);
        *x = d;
        p = u64::from(p1) | u64::from(p2);
    }
    p
}

/// `a += b` si `bit` es 1; devuelve el acarreo. `b` puede ser mas corto que `a`.
pub(crate) fn sumar_si(a: &mut [u64], b: &[u64], bit: u64) -> u64 {
    debug_assert!(b.len() <= a.len());
    let m = mascara(bit);
    let mut c = 0u64;
    for (i, x) in a.iter_mut().enumerate() {
        let y = b.get(i).map_or(0, |&y| y & m);
        let (s, c1) = x.overflowing_add(y);
        let (s, c2) = s.overflowing_add(c);
        *x = s;
        c = u64::from(c1) | u64::from(c2);
    }
    c
}

/// Cambia `a` por `b` si `bit` es 1.
fn intercambiar(a: &mut [u64], b: &mut [u64], bit: u64) {
    debug_assert_eq!(a.len(), b.len());
    let m = mascara(bit);
    for (x, y) in a.iter_mut().zip(b) {
        let d = (*x ^ *y) & m;
        *x ^= d;
        *y ^= d;
    }
}

/// `a >>= 1` si `bit` es 1, con `alto` (0 o 1) como nuevo bit de arriba.
pub(crate) fn mitad_si(a: &mut [u64], alto: u64, bit: u64) {
    let m = mascara(bit);
    let mut arriba = alto;
    for x in a.iter_mut().rev() {
        let nuevo = (*x >> 1) | (arriba << 63);
        arriba = *x & 1;
        *x = (*x & !m) | (nuevo & m);
    }
}

/// `a <<= 1` si `bit` es 1; devuelve el bit que sale por arriba.
fn doblar_si(a: &mut [u64], bit: u64) -> u64 {
    let m = mascara(bit);
    let mut c = 0u64;
    for x in a.iter_mut() {
        let sale = *x >> 63;
        let nuevo = (*x << 1) | c;
        c = sale;
        *x = (*x & !m) | (nuevo & m);
    }
    c & bit
}

/// `a * b` entero, de `a.len() + b.len()` palabras.
pub(crate) fn producto(a: &[u64], b: &[u64]) -> Num {
    let mut p = Num::cero(a.len() + b.len());
    for (i, &y) in b.iter().enumerate() {
        let mut c = 0u128;
        for (j, &x) in a.iter().enumerate() {
            // (2^64 - 1)^2 + 2 (2^64 - 1) = 2^128 - 1: no desborda.
            c += u128::from(x) * u128::from(y) + u128::from(p[i + j]);
            p[i + j] = c as u64;
            c >>= 64;
        }
        p[i + a.len()] = c as u64;
    }
    p
}

/// Cociente y resto de `x / d` (`d` no cero), un bit por paso: el tiempo solo depende de las longitudes.
pub(crate) fn dividir(x: &[u64], d: &[u64]) -> (Num, Num) {
    let (mut q, mut r) = (Num::cero(x.len()), Num::cero(d.len()));
    for i in (0..64 * x.len()).rev() {
        let acarreo = doblar_si(&mut r, 1);
        r[0] |= x[i / 64] >> (i % 64) & 1;
        let cabe = acarreo | (1 ^ menor_bit(&r, d));
        restar_si(&mut r, d, cabe);
        q[i / 64] |= cabe << (i % 64);
    }
    (q, r)
}

/// Maximo comun divisor (GCD binario con un numero fijo de pasos). Misma longitud, no los dos cero.
pub(crate) fn mcd(x: &[u64], y: &[u64]) -> Num {
    let n = x.len();
    let (mut a, mut b) = (Num::de(n, x), Num::de(n, y));
    let mut doses = 0u64;
    for _ in 0..64 * n {
        let pares = 1 ^ ((a[0] | b[0]) & 1);
        mitad_si(&mut a, 0, pares);
        mitad_si(&mut b, 0, pares);
        doses += pares;
    }
    // Al menos uno es impar: que sea `b`.
    let cambiar = 1 ^ (b[0] & 1);
    intercambiar(&mut a, &mut b, cambiar);
    for _ in 0..128 * n {
        let impar = a[0] & 1;
        let menor = impar & menor_bit(&a, &b);
        intercambiar(&mut a, &mut b, menor);
        restar_si(&mut a, &b, impar);
        mitad_si(&mut a, 0, 1);
    }
    for i in 0..64 * n as u64 {
        doblar_si(&mut b, i.wrapping_sub(doses) >> 63);
    }
    b
}

/// `x^-1 mod m` con `m` impar y `x < m` (GCD binario extendido, `128 n` pasos siempre). `None` si no son coprimos, lo
/// unico sobre lo que se ramifica.
pub(crate) fn inverso_impar(x: &[u64], m: &[u64]) -> Option<Num> {
    let n = m.len();
    debug_assert!((x.len() == n) & (m[0] & 1 == 1));
    // `a = u x` y `b = v x` (mod m), con `b` siempre impar.
    let (mut a, mut b) = (Num::de(n, x), Num::de(n, m));
    let (mut u, mut v) = (Num::de(n, &[1]), Num::cero(n));
    for _ in 0..128 * n {
        let impar = a[0] & 1;
        let menor = impar & menor_bit(&a, &b);
        intercambiar(&mut a, &mut b, menor);
        intercambiar(&mut u, &mut v, menor);
        restar_si(&mut a, &b, impar);
        let prestamo = restar_si(&mut u, &v, impar);
        sumar_si(&mut u, m, prestamo);
        mitad_si(&mut a, 0, 1);
        // `u / 2 mod m`: si es impar, antes se le suma `m`.
        let impar = u[0] & 1;
        let acarreo = sumar_si(&mut u, m, impar);
        mitad_si(&mut u, acarreo, 1);
    }
    let resto_de_b = b[1..].iter().fold(b[0] ^ 1, |t, &w| t | w);
    (std::hint::black_box(resto_de_b) == 0).then_some(v)
}

/// Como [`inverso_impar`], pero **su tiempo depende de `x`**: solo para un valor enmascarado con un factor al azar, que
/// no guarda relacion con nada secreto (el cegado). `m` ha de ser publico.
pub(crate) fn inverso_impar_de_enmascarado(x: &[u64], m: &[u64]) -> Option<Num> {
    let n = m.len();
    debug_assert!((x.len() == n) & (m[0] & 1 == 1));
    let (mut a, mut b) = (Num::de(n, x), Num::de(n, m));
    let (mut u, mut v) = (Num::de(n, &[1]), Num::cero(n));
    while a.iter().any(|&w| w != 0) {
        while a[0] & 1 == 0 {
            mitad_si(&mut a, 0, 1);
            let impar = u[0] & 1;
            let acarreo = sumar_si(&mut u, m, impar);
            mitad_si(&mut u, acarreo, 1);
        }
        if menor_bit(&a, &b) == 1 {
            std::mem::swap(&mut a, &mut b);
            std::mem::swap(&mut u, &mut v);
        }
        restar_si(&mut a, &b, 1);
        let prestamo = restar_si(&mut u, &v, 1);
        sumar_si(&mut u, m, prestamo);
    }
    (b[0] == 1 && b[1..].iter().all(|&w| w == 0)).then_some(v)
}

/// Un paso de la division por un divisor pequeno (`d < 2^31`, publico): `v < d 2^32` entre `d`, por Barrett (sin
/// instruccion de division, que tarda segun el valor). `inverso` es `(2^64 - 1) / d`.
fn paso_pequeno(v: u64, d: u64, inverso: u64) -> (u64, u64) {
    let q = ((u128::from(v) * u128::from(inverso)) >> 64) as u64;
    // `q` se queda corto como mucho en uno: `r < 2 d`.
    let r = v.wrapping_sub(q.wrapping_mul(d));
    let (menos, prestamo) = r.overflowing_sub(d);
    let cabe = 1 ^ u64::from(prestamo);
    let m = mascara(cabe);
    (q + cabe, (r & !m) | (menos & m))
}

/// `(2^64 - 1) / d`, del divisor publico.
fn inverso_de_divisor(d: u64) -> u64 {
    debug_assert!((d > 1) & (d < 1 << 31));
    u64::MAX / d
}

/// `x mod d`, con `d` publico.
pub(crate) fn resto_pequeno(x: &[u64], d: u64) -> u64 {
    let inverso = inverso_de_divisor(d);
    x.iter().rev().fold(0, |r, &w| {
        let (_, r) = paso_pequeno((r << 32) | (w >> 32), d, inverso);
        paso_pequeno((r << 32) | (w & 0xffff_ffff), d, inverso).1
    })
}

/// `x /= d` (`d` publico); devuelve el resto.
pub(crate) fn dividir_pequeno(x: &mut [u64], d: u64) -> u64 {
    let inverso = inverso_de_divisor(d);
    let mut r = 0;
    for w in x.iter_mut().rev() {
        let (alto, r1) = paso_pequeno((r << 32) | (*w >> 32), d, inverso);
        let (bajo, r2) = paso_pequeno((r1 << 32) | (*w & 0xffff_ffff), d, inverso);
        *w = (alto << 32) | bajo;
        r = r2;
    }
    r
}

/// [`cios`] con la longitud conocida al compilar, para los factores de RSA-2048 y 3072: el compilador quita indices y
/// contadores (un 20 % menos). La longitud es publica.
#[inline(always)]
fn cios_fijo<const N: usize>(t: &mut [u64], a: &[u64], b: &[u64], m: &[u64], inv: u64) -> u64 {
    match (<&mut [u64; N]>::try_from(t), <&[u64; N]>::try_from(a), <&[u64; N]>::try_from(b), <&[u64; N]>::try_from(m)) {
        (Ok(t), Ok(a), Ok(b), Ok(m)) => cios(t, a, b, m, inv),
        _ => unreachable!("las cuatro miden N"),
    }
}

fn cios_por_tamano(t: &mut [u64], a: &[u64], b: &[u64], m: &[u64], inv: u64) -> u64 {
    match m.len() {
        16 => cios_fijo::<16>(t, a, b, m, inv),
        24 => cios_fijo::<24>(t, a, b, m, inv),
        _ => cios(t, a, b, m, inv),
    }
}

/// Modulo impar de longitud fija, que puede ser secreto, para multiplicar en la forma de Montgomery (`R = 2^(64 n)`).
pub(crate) struct Mont {
    m: Num,
    /// `-m^-1 mod 2^64`.
    inv: u64,
    /// `R^2 mod m`.
    r2: Num,
    /// El entero uno (no en la forma de Montgomery).
    uno: Num,
}

impl Mont {
    /// `None` si `m` es par o menor que 3.
    pub(crate) fn nuevo(m: &[u64]) -> Option<Mont> {
        let n = m.len();
        let alto = m.iter().skip(1).fold(0, |t, &w| t | w);
        if n == 0 || m[0] & 1 == 0 || (alto == 0 && m[0] < 3) {
            return None;
        }
        let m0 = m[0];
        let mut inv = m0;
        for _ in 0..5 {
            inv = inv.wrapping_mul(2u64.wrapping_sub(m0.wrapping_mul(inv)));
        }
        // Doblando desde una potencia de 2 menor que `m` queda `R 2^n`, y seis cuadrados de Montgomery (cada uno dobla
        // el exponente de 2 que acompana a `R`) dan `R 2^(64 n) = R^2`. La longitud de `m` en palabras es publica.
        let desde = if m[n - 1] != 0 { n - 1 } else { 0 };
        let mut r2 = Num::cero(n);
        r2[desde] = 1;
        for _ in 0..64 * (n - desde) + n {
            let acarreo = doblar_si(&mut r2, 1);
            let bit = acarreo | (1 ^ menor_bit(&r2, m));
            restar_si(&mut r2, m, bit);
        }
        let mut md = Mont { m: Num::de(n, m), inv: inv.wrapping_neg(), r2, uno: Num::de(n, &[1]) };
        let mut t = Num::cero(n);
        for _ in 0..6 {
            md.mul(&mut t, &md.r2, &md.r2);
            std::mem::swap(&mut md.r2, &mut t);
        }
        Some(md)
    }

    pub(crate) fn n(&self) -> usize {
        self.m.len()
    }

    pub(crate) fn m(&self) -> &[u64] {
        &self.m
    }

    /// `out = a b R^-1 mod m`, con `b < m` y `a` cualquiera de `n` palabras (`a b + q m < 2 m R`).
    pub(crate) fn mul(&self, out: &mut [u64], a: &[u64], b: &[u64]) {
        debug_assert!(menor_bit(b, &self.m) == 1);
        out.fill(0);
        let alto = cios_por_tamano(out, a, b, &self.m, self.inv);
        let bit = alto | (1 ^ menor_bit(out, &self.m));
        restar_si(out, &self.m, bit);
    }

    /// `a R mod m`, con `a` cualquiera de `n` palabras.
    pub(crate) fn entrar(&self, a: &[u64]) -> Num {
        let mut out = Num::cero(self.n());
        self.mul(&mut out, a, &self.r2);
        out
    }

    /// De la forma de Montgomery.
    pub(crate) fn salir(&self, a: &[u64]) -> Num {
        let mut out = Num::cero(self.n());
        self.mul(&mut out, a, &self.uno);
        out
    }

    /// `a + b mod m`, en `a`, con `a, b < m`.
    pub(crate) fn sumar(&self, a: &mut [u64], b: &[u64]) {
        let acarreo = sumar_si(a, b, 1);
        let bit = acarreo | (1 ^ menor_bit(a, &self.m));
        restar_si(a, &self.m, bit);
    }

    /// `a - b mod m`, en `a`, con `a, b < m`.
    pub(crate) fn restar(&self, a: &mut [u64], b: &[u64]) {
        let prestamo = restar_si(a, b, 1);
        sumar_si(a, &self.m, prestamo);
    }

    /// `x mod m` para `x` de cualquier longitud, a trozos de `n` palabras desde arriba (`acc R + trozo`).
    pub(crate) fn reducir(&self, x: &[u64]) -> Num {
        let n = self.n();
        let mut acc = Num::cero(n);
        for trozo in x.chunks(n).rev() {
            let mut subido = self.entrar(&acc);
            let bajo = self.salir(&self.entrar(&Num::de(n, trozo)));
            self.sumar(&mut subido, &bajo);
            acc = subido;
        }
        acc
    }

    /// `base^e` en la forma de Montgomery, con `e` secreto: ventanas fijas de 4 bits sobre todas las palabras de `e`
    /// (sean o no cero), y cada sumando se elige recorriendo las 16 entradas de la tabla.
    pub(crate) fn potencia(&self, base: &[u64], e: &[u64]) -> Num {
        let n = self.n();
        let mut tabla = Num::cero(16 * n);
        tabla[..n].copy_from_slice(&self.salir(&self.r2));
        tabla[n..2 * n].copy_from_slice(base);
        for i in 2..16 {
            let (antes, ahora) = tabla.split_at_mut(i * n);
            self.mul(&mut ahora[..n], &antes[(i - 1) * n..], base);
        }
        let mut r = Num::de(n, &tabla[..n]);
        let (mut t, mut sumando) = (Num::cero(n), Num::cero(n));
        for w in (0..16 * e.len()).rev() {
            for _ in 0..4 {
                self.mul(&mut t, &r, &r);
                std::mem::swap(&mut r, &mut t);
            }
            let digito = e[w / 16] >> (4 * (w % 16)) & 15;
            for (j, entrada) in (0u64..).zip(tabla.chunks_exact(n)) {
                // 1 si `digito == j` (los dos menores que 16).
                let es = (digito ^ j).wrapping_sub(1) >> 63;
                elegir(&mut sumando, entrada, es);
            }
            self.mul(&mut t, &r, &sumando);
            std::mem::swap(&mut r, &mut t);
        }
        r
    }

    /// `base^e` en la forma de Montgomery, con `e` (big-endian) **publico** y `base` secreta.
    pub(crate) fn potencia_exp_publico(&self, base: &[u64], e: &[u8]) -> Num {
        let n = self.n();
        let mut r = self.salir(&self.r2);
        let mut t = Num::cero(n);
        for byte in e {
            for bit in (0..8).rev() {
                self.mul(&mut t, &r, &r);
                std::mem::swap(&mut r, &mut t);
                if byte >> bit & 1 == 1 {
                    self.mul(&mut t, &r, base);
                    std::mem::swap(&mut r, &mut t);
                }
            }
        }
        r
    }
}

#[cfg(test)]
mod tests;
