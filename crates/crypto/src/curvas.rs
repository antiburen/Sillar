//! Puntos de P-256, P-384 y P-521 y verificacion de firmas ECDSA (FIPS 186-5, 6.4.2). Lo que toca claves privadas
//! (generar, ECDH y firmar) esta en [`privado`].
//!
//! Coordenadas proyectivas homogeneas y las formulas completas para `a = -3` de Renes, Costello y Batina («Complete
//! addition formulas for prime order elliptic curves», 2016, algoritmos 4 y 6): la misma secuencia de operaciones vale
//! para cualquier par de puntos (iguales, opuestos o el del infinito), sin casos aparte. Campo y escalares van en la
//! forma de Montgomery de [`num`](crate::num). Sumar y doblar son de tiempo constante; el producto escalar de este
//! archivo es solo el de verificar, de tiempo variable.

use std::sync::LazyLock;

use sillar_sys::crypto::keys::Curve;

use crate::num::{self, Modulo};
use crate::wipe_u64;

pub mod privado;

/// Parametros de dominio de NIST SP 800-186, 3.2.1 (los de FIPS 186-4, D.1.2), en hexadecimal: primo del campo `p`,
/// orden `n` del punto base, coeficiente `b` de `y^2 = x^3 - 3x + b` y punto base `G`. Cofactor 1.
struct Dominio {
    p: &'static str,
    n: &'static str,
    b: &'static str,
    gx: &'static str,
    gy: &'static str,
    /// Bytes de una coordenada y de un escalar.
    largo: usize,
}

const D256: Dominio = Dominio {
    p: "ffffffff00000001000000000000000000000000ffffffffffffffffffffffff",
    n: "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551",
    b: "5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b",
    gx: "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296",
    gy: "4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5",
    largo: 32,
};

const D384: Dominio = Dominio {
    p: "fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff",
    n: "ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973",
    b: "b3312fa7e23ee7e4988e056be3f82d19181d9c6efe8141120314088f5013875ac656398d8a2ed19d2a85c8edd3ec2aef",
    gx: "aa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7",
    gy: "3617de4a96262c6f5d9e98bf9292dc29f8f41dbd289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5f",
    largo: 48,
};

const D521: Dominio = Dominio {
    p: "01ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
    n: "01fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffa51868783bf2f966b7fcc0148f709a5d03bb5c9b8899c47aebb6fb71e91386409",
    b: "0051953eb9618e1c9a1f929a21a0b68540eea2da725b99b315f3b8b489918ef109e156193951ec7e937b1652c0bd3bb1bf073573df883d2c34f1ef451fd46b503f00",
    gx: "00c6858e06b70404e9cd9e3ecb662395b4429c648139053fb521f828af606b4d3dbaa14b5e77efe75928fe1dc127a2ffa8de3348b3c1856a429bf97e7e31c2e5bd66",
    gy: "011839296a789a3bc0045c8a5fb42c7d1bd998f54449579b446817afbd17273e662c97ee72995ef42640c550b9013fad0761353c7086a272c24088be94769fd16650",
    largo: 66,
};

fn hex<const N: usize>(s: &str) -> [u64; N] {
    let mut out = [0u64; N];
    for (i, c) in s.bytes().rev().enumerate() {
        out[i / 16] |= u64::from((c as char).to_digit(16).expect("constante hexadecimal")) << (4 * (i % 16));
    }
    out
}

/// Punto `(X : Y : Z)` en la forma de Montgomery; `x = X/Z`, `y = Y/Z`, y el del infinito es `(0 : 1 : 0)`.
/// No es `Copy` y se borra al soltarse: con una privada o un nonce por medio, sus coordenadas los delatan.
#[derive(Clone)]
struct Punto<const N: usize> {
    x: [u64; N],
    y: [u64; N],
    z: [u64; N],
}

impl<const N: usize> Drop for Punto<N> {
    fn drop(&mut self) {
        wipe_u64(&mut self.x);
        wipe_u64(&mut self.y);
        wipe_u64(&mut self.z);
    }
}

struct Curva<const N: usize> {
    p: Modulo<[u64; N]>,
    n: Modulo<[u64; N]>,
    b: [u64; N],
    /// `0 G, 1 G, ..., 15 G`.
    tabla_g: [Punto<N>; 16],
    largo: usize,
}

static P256: LazyLock<Curva<4>> = LazyLock::new(|| Curva::nueva(&D256));
static P384: LazyLock<Curva<6>> = LazyLock::new(|| Curva::nueva(&D384));
static P521: LazyLock<Curva<9>> = LazyLock::new(|| Curva::nueva(&D521));

impl<const N: usize> Curva<N> {
    fn nueva(d: &Dominio) -> Curva<N> {
        let p = Modulo::nuevo(hex::<N>(d.p)).expect("p es impar");
        let n = Modulo::nuevo(hex::<N>(d.n)).expect("n es impar");
        let b = p.entrar(&hex(d.b));
        let g = Punto { x: p.entrar(&hex(d.gx)), y: p.entrar(&hex(d.gy)), z: *p.uno() };
        let cero = Punto { x: p.cero(), y: *p.uno(), z: p.cero() };
        let mut c = Curva { p, n, b, tabla_g: std::array::from_fn(|_| cero.clone()), largo: d.largo };
        c.tabla_g = c.tabla(&g);
        c
    }

    fn infinito(&self) -> Punto<N> {
        Punto { x: self.p.cero(), y: *self.p.uno(), z: self.p.cero() }
    }

    /// Suma completa (algoritmo 4). Los nombres de las variables son los del articulo.
    fn sumar(&self, a: &Punto<N>, b: &Punto<N>) -> Punto<N> {
        let f = &self.p;
        let mas = |a: &[u64; N], b: &[u64; N]| f.sumar(a, b);
        let menos = |a: &[u64; N], b: &[u64; N]| f.restar(a, b);
        let por = |a: &[u64; N], b: &[u64; N]| f.mul(a, b);
        let t0 = por(&a.x, &b.x);
        let t1 = por(&a.y, &b.y);
        let t2 = por(&a.z, &b.z);
        let t3 = por(&mas(&a.x, &a.y), &mas(&b.x, &b.y));
        let t3 = menos(&t3, &mas(&t0, &t1));
        let t4 = por(&mas(&a.y, &a.z), &mas(&b.y, &b.z));
        let t4 = menos(&t4, &mas(&t1, &t2));
        let x3 = por(&mas(&a.x, &a.z), &mas(&b.x, &b.z));
        let y3 = menos(&x3, &mas(&t0, &t2));
        let z3 = por(&self.b, &t2);
        let x3 = menos(&y3, &z3);
        let z3 = mas(&x3, &x3);
        let x3 = mas(&x3, &z3);
        let z3 = menos(&t1, &x3);
        let x3 = mas(&t1, &x3);
        let y3 = por(&self.b, &y3);
        let t1 = mas(&t2, &t2);
        let t2 = mas(&t1, &t2);
        let y3 = menos(&y3, &t2);
        let y3 = menos(&y3, &t0);
        let t1 = mas(&y3, &y3);
        let y3 = mas(&t1, &y3);
        let t1 = mas(&t0, &t0);
        let t0 = mas(&t1, &t0);
        let t0 = menos(&t0, &t2);
        let t1 = por(&t4, &y3);
        let t2 = por(&t0, &y3);
        let y3 = por(&x3, &z3);
        let y3 = mas(&y3, &t2);
        let x3 = por(&t3, &x3);
        let x3 = menos(&x3, &t1);
        let z3 = por(&t4, &z3);
        let t1 = por(&t3, &t0);
        let z3 = mas(&z3, &t1);
        Punto { x: x3, y: y3, z: z3 }
    }

    /// Doblado completo (algoritmo 6).
    fn doblar(&self, a: &Punto<N>) -> Punto<N> {
        let f = &self.p;
        let mas = |a: &[u64; N], b: &[u64; N]| f.sumar(a, b);
        let menos = |a: &[u64; N], b: &[u64; N]| f.restar(a, b);
        let por = |a: &[u64; N], b: &[u64; N]| f.mul(a, b);
        let t0 = por(&a.x, &a.x);
        let t1 = por(&a.y, &a.y);
        let t2 = por(&a.z, &a.z);
        let t3 = por(&a.x, &a.y);
        let t3 = mas(&t3, &t3);
        let z3 = por(&a.x, &a.z);
        let z3 = mas(&z3, &z3);
        let y3 = por(&self.b, &t2);
        let y3 = menos(&y3, &z3);
        let x3 = mas(&y3, &y3);
        let y3 = mas(&x3, &y3);
        let x3 = menos(&t1, &y3);
        let y3 = mas(&t1, &y3);
        let y3 = por(&x3, &y3);
        let x3 = por(&x3, &t3);
        let t3 = mas(&t2, &t2);
        let t2 = mas(&t2, &t3);
        let z3 = por(&self.b, &z3);
        let z3 = menos(&z3, &t2);
        let z3 = menos(&z3, &t0);
        let t3 = mas(&z3, &z3);
        let z3 = mas(&z3, &t3);
        let t3 = mas(&t0, &t0);
        let t0 = mas(&t3, &t0);
        let t0 = menos(&t0, &t2);
        let t0 = por(&t0, &z3);
        let y3 = mas(&y3, &t0);
        let t0 = por(&a.y, &a.z);
        let t0 = mas(&t0, &t0);
        let z3 = por(&t0, &z3);
        let x3 = menos(&x3, &z3);
        let z3 = por(&t0, &t1);
        let z3 = mas(&z3, &z3);
        let z3 = mas(&z3, &z3);
        Punto { x: x3, y: y3, z: z3 }
    }

    /// El punto afin `(x, y)` si las dos coordenadas miden lo que deben, son menores que `p` y esta en la curva. El del
    /// infinito no tiene coordenadas afines (y `(0, 0)` no esta en la curva porque `b` no es cero).
    fn afin(&self, x: &[u8], y: &[u8]) -> Option<Punto<N>> {
        let leer = |b: &[u8]| {
            let mut v = [0u64; N];
            (b.len() == self.largo && num::de_bytes(&mut v, b) && num::menor(&v, self.p.m())).then(|| self.p.entrar(&v))
        };
        let (x, y) = (leer(x)?, leer(y)?);
        let f = &self.p;
        let x3 = f.mul(&f.mul(&x, &x), &x);
        let tres_x = f.sumar(&f.sumar(&x, &x), &x);
        let derecha = f.sumar(&f.restar(&x3, &tres_x), &self.b);
        num::iguales(&f.mul(&y, &y), &derecha).then_some(Punto { x, y, z: *f.uno() })
    }

    fn tabla(&self, q: &Punto<N>) -> [Punto<N>; 16] {
        let mut t: [Punto<N>; 16] = std::array::from_fn(|_| self.infinito());
        for i in 1..16 {
            t[i] = self.sumar(&t[i - 1], q);
        }
        t
    }

    /// `u1 G + u2 Q` (truco de Shamir con ventanas de 4 bits). Los indices de las tablas y las sumas que se saltan
    /// salen de los escalares: **solo para verificar**, donde todo es publico.
    fn doble_mul_publico(&self, u1: &[u64; N], u2: &[u64; N], q: &Punto<N>) -> Punto<N> {
        let tabla_q = self.tabla(q);
        let mut r = self.infinito();
        // Las ventanas de cabeza a cero (P-521 deja libres doce) no hay que doblarlas.
        for i in (0..num::bits_publico(u1).max(num::bits_publico(u2)).div_ceil(4)).rev() {
            for _ in 0..4 {
                r = self.doblar(&r);
            }
            for (u, tabla) in [(u1, &self.tabla_g), (u2, &tabla_q)] {
                let d = (u[i / 16] >> (4 * (i % 16)) & 15) as usize;
                if d != 0 {
                    r = self.sumar(&r, &tabla[d]);
                }
            }
        }
        r
    }

    /// Un `r` o `s` de una firma: big-endian, en `[1, n - 1]`.
    fn escalar(&self, b: &[u8]) -> Option<[u64; N]> {
        let mut v = [0u64; N];
        (num::de_bytes(&mut v, b) && !num::es_cero(&v) && num::menor(&v, self.n.m())).then_some(v)
    }

    /// El entero de un resumen (FIPS 186-5, 6.4.1, pasos 2 y 3): sus bits de la izquierda, tantos como tiene `n` como
    /// mucho, reducido modulo `n`. La norma admite el resumen de cualquier funcion y esa regla vale para cualquier
    /// longitud (CNG, igual); vacio no es un resumen y `e = 0` deja firmar sin la privada: se rechaza antes.
    fn entero_de_resumen(&self, resumen: &[u8]) -> [u64; N] {
        // Menor que 2^bits(n) <= 2n.
        self.n.reducir_una(self.de_la_izquierda(&resumen[..resumen.len().min(self.largo)]))
    }

    /// Los `bits(n)` de la izquierda de `b` (de `largo` bytes como mucho), sin reducir.
    fn de_la_izquierda(&self, b: &[u8]) -> [u64; N] {
        let mut e = [0u64; N];
        num::de_bytes(&mut e, b);
        let sobran = (8 * b.len()).saturating_sub(num::bits_publico(self.n.m()));
        // Solo pasa con P-521 (521 bits en 66 bytes), y son menos de 8.
        if sobran > 0 {
            for i in 0..N {
                let arriba = if i + 1 < N { e[i + 1] << (64 - sobran) } else { 0 };
                e[i] = e[i] >> sobran | arriba;
            }
        }
        e
    }

    fn verificar_publico(&self, x: &[u8], y: &[u8], resumen: &[u8], firma: &[u8]) -> bool {
        if resumen.is_empty() || firma.len() != 2 * self.largo {
            return false;
        }
        let Some(q) = self.afin(x, y) else { return false };
        let (r, s) = firma.split_at(self.largo);
        let (Some(r), Some(s)) = (self.escalar(r), self.escalar(s)) else { return false };
        let (n, p) = (&self.n, &self.p);
        // `w = s^-1 R`; el producto de Montgomery con `e` o `r` en forma normal quita la `R`.
        let w = n.inverso_primo_publico(&n.entrar(&s));
        let u1 = n.mul(&self.entero_de_resumen(resumen), &w);
        let u2 = n.mul(&r, &w);
        let punto = self.doble_mul_publico(&u1, &u2, &q);
        if num::es_cero(&punto.z) {
            return false;
        }
        // Vale si `x mod n = r`, con `x = X/Z`: sin invertir `Z`, `X = r Z`, o `X = (r + n) Z` si `r + n < p`.
        let es_x = |v: &[u64; N]| num::iguales(&p.mul(&p.entrar(v), &punto.z), &punto.x);
        if es_x(&r) {
            return true;
        }
        let mut otro = r;
        let acarreo = num::sumar(&mut otro, n.m());
        acarreo == 0 && num::menor(&otro, p.m()) && es_x(&otro)
    }
}

/// Si `(x, y)`, big-endian del tamano de la curva, es un punto de ella distinto del infinito (validacion de clave
/// publica de SP 800-56A, 5.6.2.3; con cofactor 1 no hace falta comprobar el orden).
pub fn punto_valido(curva: Curve, x: &[u8], y: &[u8]) -> bool {
    match curva {
        Curve::P256 => P256.afin(x, y).is_some(),
        Curve::P384 => P384.afin(x, y).is_some(),
        Curve::P521 => P521.afin(x, y).is_some(),
    }
}

/// Verifica la firma `r || s` (IEEE P1363) del `resumen` con la clave publica `(x, y)`. Todo es publico.
pub fn verificar_ecdsa_publico(curva: Curve, x: &[u8], y: &[u8], resumen: &[u8], firma: &[u8]) -> bool {
    match curva {
        Curve::P256 => P256.verificar_publico(x, y, resumen, firma),
        Curve::P384 => P384.verificar_publico(x, y, resumen, firma),
        Curve::P521 => P521.verificar_publico(x, y, resumen, firma),
    }
}

#[cfg(test)]
mod tests;
