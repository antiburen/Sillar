//! Enteros grandes sin signo y aritmetica modular de Montgomery, para RSA y las curvas de NIST.
//!
//! Palabras de 64 bits, la menos significativa primero. El producto es el CIOS de Montgomery (Koc, Acar y Kaliski,
//! «Analyzing and comparing Montgomery multiplication algorithms», 1996).
//!
//! **Tiempo:** constante respecto a los **valores** (sin ramas ni indices que dependan de ellos), para que sirva
//! tambien con claves privadas; lo que no lo es termina en `_publico` y solo admite datos publicos. La longitud en
//! palabras y en bits del modulo es publica. Los temporales de [`Modulo`] no se borran: con arreglos fijos los limpia
//! quien usa secretos (`curvas::privado` borra su tramo de pila al salir). Con `Vec` solo vale para datos publicos: la
//! privada de RSA va por [`secreto`], que no reserva por producto y borra.

pub(crate) mod secreto;

/// Operandos: un arreglo fijo (curvas) o un `Vec` (RSA publico), siempre de la longitud del modulo.
pub trait Palabras: Clone + AsRef<[u64]> + AsMut<[u64]> {}

impl<T: Clone + AsRef<[u64]> + AsMut<[u64]>> Palabras for T {}

/// `a += b` (misma longitud); devuelve el acarreo, 0 o 1.
pub fn sumar(a: &mut [u64], b: &[u64]) -> u64 {
    debug_assert_eq!(a.len(), b.len());
    let mut c = 0u64;
    for (x, &y) in a.iter_mut().zip(b) {
        let (s, c1) = x.overflowing_add(y);
        let (s, c2) = s.overflowing_add(c);
        *x = s;
        c = u64::from(c1) | u64::from(c2);
    }
    c
}

/// `a -= b` (misma longitud); devuelve el prestamo, 0 o 1.
pub fn restar(a: &mut [u64], b: &[u64]) -> u64 {
    debug_assert_eq!(a.len(), b.len());
    let mut p = 0u64;
    for (x, &y) in a.iter_mut().zip(b) {
        let (d, p1) = x.overflowing_sub(y);
        let (d, p2) = d.overflowing_sub(p);
        *x = d;
        p = u64::from(p1) | u64::from(p2);
    }
    p
}

/// Copia `b` en `a` si `bit` es 1 y la deja como esta si es 0, recorriendo lo mismo en los dos casos.
pub fn elegir(a: &mut [u64], b: &[u64], bit: u64) {
    debug_assert_eq!(a.len(), b.len());
    debug_assert!(bit <= 1);
    let mascara = std::hint::black_box(bit).wrapping_neg();
    for (x, &y) in a.iter_mut().zip(b) {
        *x = (*x & !mascara) | (y & mascara);
    }
}

pub fn es_cero(a: &[u64]) -> bool {
    std::hint::black_box(a.iter().fold(0, |t, &x| t | x)) == 0
}

/// Misma longitud.
pub fn iguales(a: &[u64], b: &[u64]) -> bool {
    debug_assert_eq!(a.len(), b.len());
    std::hint::black_box(a.iter().zip(b).fold(0, |t, (&x, &y)| t | (x ^ y))) == 0
}

/// `a < b` (misma longitud).
pub fn menor(a: &[u64], b: &[u64]) -> bool {
    debug_assert_eq!(a.len(), b.len());
    let mut p = 0u64;
    for (&x, &y) in a.iter().zip(b) {
        let (d, p1) = x.overflowing_sub(y);
        let (_, p2) = d.overflowing_sub(p);
        p = u64::from(p1) | u64::from(p2);
    }
    std::hint::black_box(p) == 1
}

/// Lee un entero big-endian en `out`. `false` si no cabe.
pub fn de_bytes(out: &mut [u64], b: &[u8]) -> bool {
    out.fill(0);
    let mut sobra = 0u8;
    for (i, &x) in b.iter().rev().enumerate() {
        match out.get_mut(i / 8) {
            Some(w) => *w |= u64::from(x) << (8 * (i % 8)),
            None => sobra |= x,
        }
    }
    sobra == 0
}

/// Escribe los `out.len()` bytes bajos de `a`, big-endian.
pub fn a_bytes(a: &[u64], out: &mut [u8]) {
    for (i, x) in out.iter_mut().rev().enumerate() {
        *x = a.get(i / 8).map_or(0, |w| (w >> (8 * (i % 8))) as u8);
    }
}

/// Longitud en bits. Depende de cuales son las palabras altas: solo para modulos, cuya longitud es publica.
pub fn bits_publico(a: &[u64]) -> usize {
    a.iter().rposition(|&w| w != 0).map_or(0, |i| 64 * i + 64 - a[i].leading_zeros() as usize)
}

/// `t = (a * b + q * m) / 2^(64 n)`, menor que `2m` si `a, b < m`: devuelve la palabra que no cabe en `t` (0 o 1).
/// `t` llega a cero y las cuatro tienen la longitud de `m`.
#[inline(always)]
fn cios(t: &mut [u64], a: &[u64], b: &[u64], m: &[u64], inv: u64) -> u64 {
    let n = m.len();
    debug_assert!((t.len() == n) & (a.len() == n) & (b.len() == n));
    let (t, a, b) = (&mut t[..n], &a[..n], &b[..n]);
    let mut alto = 0u64;
    for &bi in b {
        let mut c = 0u128;
        for j in 0..n {
            // (2^64 - 1)^2 + 2 (2^64 - 1) = 2^128 - 1: no desborda.
            c += u128::from(a[j]) * u128::from(bi) + u128::from(t[j]);
            t[j] = c as u64;
            c >>= 64;
        }
        let s = u128::from(alto) + c;
        let (arriba, mas_arriba) = (s as u64, (s >> 64) as u64);
        let q = t[0].wrapping_mul(inv);
        let mut c = (u128::from(q) * u128::from(m[0]) + u128::from(t[0])) >> 64;
        for j in 1..n {
            c += u128::from(q) * u128::from(m[j]) + u128::from(t[j]);
            t[j - 1] = c as u64;
            c >>= 64;
        }
        let s = u128::from(arriba) + c;
        t[n - 1] = s as u64;
        alto = mas_arriba + (s >> 64) as u64;
    }
    alto
}

/// Un modulo impar con lo que hace falta para multiplicar en la forma de Montgomery (`a R mod m`, `R = 2^(64 n)`).
#[derive(Clone)]
pub struct Modulo<P: Palabras> {
    m: P,
    /// `-m^-1 mod 2^64`.
    inv: u64,
    /// `R mod m`: el uno.
    uno: P,
    /// `R^2 mod m`.
    r2: P,
}

impl<P: Palabras> Modulo<P> {
    /// `None` si `m` es par o menor que 3.
    pub fn nuevo(m: P) -> Option<Modulo<P>> {
        let n = m.as_ref().len();
        let bits = bits_publico(m.as_ref());
        if bits < 2 || m.as_ref()[0] & 1 == 0 {
            return None;
        }
        // Newton: `m0` ya es su inverso modulo 8 y cada paso dobla los bits buenos.
        let m0 = m.as_ref()[0];
        let mut inv = m0;
        for _ in 0..5 {
            inv = inv.wrapping_mul(2u64.wrapping_sub(m0.wrapping_mul(inv)));
        }
        let mut cero = m.clone();
        cero.as_mut().fill(0);
        let mut md = Modulo { m, inv: inv.wrapping_neg(), uno: cero.clone(), r2: cero };
        // 2^(bits - 1) < m; doblando hasta 2^(64 n) queda R mod m.
        let mut x = md.cero();
        x.as_mut()[(bits - 1) / 64] = 1 << ((bits - 1) % 64);
        for _ in bits - 1..64 * n {
            x = md.sumar(&x, &x);
        }
        md.uno = x.clone();
        // R 2^n, y seis cuadrados de Montgomery (cada uno dobla el exponente de 2) dan R 2^(64 n) = R^2.
        for _ in 0..n {
            x = md.sumar(&x, &x);
        }
        for _ in 0..6 {
            x = md.mul(&x, &x);
        }
        md.r2 = x;
        Some(md)
    }

    pub fn m(&self) -> &P {
        &self.m
    }

    pub fn uno(&self) -> &P {
        &self.uno
    }

    pub fn cero(&self) -> P {
        let mut z = self.m.clone();
        z.as_mut().fill(0);
        z
    }

    /// `s + alto * 2^(64 n)`, menor que `2m`, reducido modulo `m`.
    fn reducir_con(&self, mut s: P, alto: u64) -> P {
        let mut t = s.clone();
        let prestamo = restar(t.as_mut(), self.m.as_ref());
        elegir(s.as_mut(), t.as_ref(), alto | (prestamo ^ 1));
        s
    }

    /// Si `a < m`. Solo para las comprobaciones de depuracion de los contratos.
    fn reducido(&self, a: &P) -> bool {
        menor(a.as_ref(), self.m.as_ref())
    }

    /// `a mod m` con `a < 2m`.
    pub fn reducir_una(&self, a: P) -> P {
        debug_assert!({
            let mut t = a.clone();
            let prestamo = restar(t.as_mut(), self.m.as_ref());
            (prestamo == 1) | self.reducido(&t)
        });
        self.reducir_con(a, 0)
    }

    /// `a + b mod m`, con `a, b < m`.
    pub fn sumar(&self, a: &P, b: &P) -> P {
        debug_assert!(self.reducido(a) & self.reducido(b));
        let mut s = a.clone();
        let acarreo = sumar(s.as_mut(), b.as_ref());
        self.reducir_con(s, acarreo)
    }

    /// `a - b mod m`, con `a, b < m`.
    pub fn restar(&self, a: &P, b: &P) -> P {
        debug_assert!(self.reducido(a) & self.reducido(b));
        let mut d = a.clone();
        let prestamo = restar(d.as_mut(), b.as_ref());
        let mut t = d.clone();
        sumar(t.as_mut(), self.m.as_ref());
        elegir(d.as_mut(), t.as_ref(), prestamo);
        d
    }

    /// `a b R^-1 mod m`, con `a, b < m`.
    pub fn mul(&self, a: &P, b: &P) -> P {
        debug_assert!(self.reducido(a) & self.reducido(b));
        let mut t = self.cero();
        let alto = cios(t.as_mut(), a.as_ref(), b.as_ref(), self.m.as_ref(), self.inv);
        self.reducir_con(t, alto)
    }

    /// A la forma de Montgomery, con `a < m`.
    pub fn entrar(&self, a: &P) -> P {
        self.mul(a, &self.r2)
    }

    /// De la forma de Montgomery.
    pub fn salir(&self, a: &P) -> P {
        let mut uno = self.cero();
        uno.as_mut()[0] = 1;
        self.mul(a, &uno)
    }

    /// `base^e` (`e` big-endian), con `base` y el resultado en la forma de Montgomery. El tiempo depende de `e`, que
    /// ha de ser publico, y no de `base`.
    pub fn potencia_exp_publico(&self, base: &P, e: &[u8]) -> P {
        let mut r = self.uno.clone();
        let mut empezado = false;
        for byte in e {
            for bit in (0..8).rev() {
                if empezado {
                    r = self.mul(&r, &r);
                }
                if byte >> bit & 1 == 1 {
                    r = self.mul(&r, base);
                    empezado = true;
                }
            }
        }
        r
    }

    /// Inverso de `a` (forma de Montgomery) si `m` es primo: `a^(m - 2)`. El modulo ha de ser publico.
    pub fn inverso_primo_publico(&self, a: &P) -> P {
        let mut e = self.m.clone();
        let mut dos = self.cero();
        dos.as_mut()[0] = 2;
        restar(e.as_mut(), dos.as_ref());
        let mut bytes = vec![0u8; 8 * e.as_ref().len()];
        a_bytes(e.as_ref(), &mut bytes);
        self.potencia_exp_publico(a, &bytes)
    }
}

#[cfg(test)]
mod tests;
