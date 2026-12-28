//! Enteros de precision arbitraria (signo y magnitud, base 2^64). Las magnitudes de hasta
//! [`INLINE`] limbs (512 bits: el producto de dos de 256) van dentro del propio valor, sin
//! reservar memoria.

use std::cmp::Ordering;

/// Limite de tamano: acota el coste de las operaciones cuadraticas.
#[doc(hidden)] // interno de sillar-js
pub const MAX_LIMBS: usize = 1 << 14;

/// Limbs que caben sin memoria aparte.
const INLINE: usize = 8;
/// Trabajo de hasta este tamano se hace en la pila.
const SCRATCH: usize = 2 * INLINE + 1;

/// Magnitud sin ceros por arriba, del limb bajo al alto.
#[derive(Clone)]
#[doc(hidden)] // interno de sillar-js
pub struct Mag(Repr);

#[derive(Clone)]
enum Repr {
    Inline(u8, [u64; INLINE]),
    Heap(Vec<u64>),
}

impl Default for Mag {
    fn default() -> Mag {
        Mag(Repr::Inline(0, [0; INLINE]))
    }
}
impl std::ops::Deref for Mag {
    type Target = [u64];
    #[inline]
    fn deref(&self) -> &[u64] {
        match &self.0 {
            Repr::Inline(n, d) => &d[..usize::from(*n).min(INLINE)],
            Repr::Heap(v) => v,
        }
    }
}
impl PartialEq for Mag {
    fn eq(&self, o: &Mag) -> bool {
        self[..] == o[..]
    }
}
impl Eq for Mag {}
impl std::fmt::Debug for Mag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self[..].fmt(f)
    }
}

fn used(v: &[u64]) -> usize {
    v.len() - v.iter().rev().take_while(|&&x| x == 0).count()
}

impl Mag {
    fn from_slice(v: &[u64]) -> Mag {
        let v = &v[..used(v)];
        if v.len() <= INLINE {
            let mut d = [0; INLINE];
            d[..v.len()].copy_from_slice(v);
            Mag(Repr::Inline(v.len() as u8, d))
        } else {
            Mag(Repr::Heap(v.to_vec()))
        }
    }
    fn from_vec(mut v: Vec<u64>) -> Mag {
        v.truncate(used(&v));
        if v.len() <= INLINE { Mag::from_slice(&v) } else { Mag(Repr::Heap(v)) }
    }
    /// La magnitud que `f` escribe sobre `len` limbs a cero.
    #[inline]
    fn build(len: usize, f: impl FnOnce(&mut [u64])) -> Mag {
        if len <= INLINE {
            // Se escribe ya en su sitio.
            let mut d = [0; INLINE];
            f(&mut d[..len]);
            Mag(Repr::Inline(used(&d) as u8, d))
        } else if len <= SCRATCH {
            let mut out = [0; SCRATCH];
            f(&mut out[..len]);
            Mag::from_slice(&out[..len])
        } else {
            let mut out = vec![0; len];
            f(&mut out);
            Mag::from_vec(out)
        }
    }
    /// Memoria aparte del propio valor.
    pub fn heap_bytes(&self) -> usize {
        match &self.0 {
            Repr::Inline(..) => 0,
            Repr::Heap(v) => v.len() * 8,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
#[doc(hidden)] // interno de sillar-js
pub struct Big {
    pub neg: bool,
    pub mag: Mag,
}

fn limb(v: &[u64], i: usize) -> u64 {
    v.get(i).copied().unwrap_or(0)
}
fn cmp_mag(a: &[u64], b: &[u64]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.iter().rev().cmp(b.iter().rev()))
}
fn add_mag(a: &[u64], b: &[u64]) -> Mag {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    Mag::build(a.len() + 1, |out| {
        let mut carry = false;
        for (i, (d, &x)) in out.iter_mut().zip(a).enumerate() {
            let (s, c1) = x.overflowing_add(limb(b, i));
            let (s, c2) = s.overflowing_add(u64::from(carry));
            (*d, carry) = (s, c1 | c2);
        }
        out[a.len()] = u64::from(carry);
    })
}
/// a - b con a >= b.
fn sub_mag(a: &[u64], b: &[u64]) -> Mag {
    Mag::build(a.len(), |out| {
        let mut borrow = false;
        for (i, (d, &x)) in out.iter_mut().zip(a).enumerate() {
            let (s, b1) = x.overflowing_sub(limb(b, i));
            let (s, b2) = s.overflowing_sub(u64::from(borrow));
            (*d, borrow) = (s, b1 | b2);
        }
    })
}
fn mul_small(v: &mut Vec<u64>, m: u64, add: u64) {
    let mut c = add;
    for x in v.iter_mut() {
        let p = u128::from(*x) * u128::from(m) + u128::from(c);
        *x = p as u64;
        c = (p >> 64) as u64;
    }
    if c > 0 {
        v.push(c);
    }
}

/// Divisor de un limb con su inverso: cada limb del cociente sale con dos multiplicaciones en
/// vez de una division de 128 bits (Moller y Granlund, "Improved division by invariant integers").
#[derive(Clone, Copy)]
struct Divisor {
    /// El divisor desplazado hasta ocupar el bit alto.
    d: u64,
    inverse: u64,
    shift: u32,
}

impl Divisor {
    /// `d` no puede ser cero.
    fn new(d: u64) -> Divisor {
        let shift = d.leading_zeros();
        let d = d << shift;
        Divisor { d, inverse: (u128::MAX / u128::from(d) - (1 << 64)) as u64, shift }
    }
    /// Cociente y resto de `high:low` entre `d` ya normalizado; `high < d`.
    #[inline]
    fn step(&self, high: u64, low: u64) -> (u64, u64) {
        let p = (u128::from(self.inverse) * u128::from(high)).wrapping_add(u128::from(high) << 64 | u128::from(low));
        let (mut q, fraction) = (((p >> 64) as u64).wrapping_add(1), p as u64);
        let mut r = low.wrapping_sub(q.wrapping_mul(self.d));
        if r > fraction {
            q = q.wrapping_sub(1);
            r = r.wrapping_add(self.d);
        }
        if r >= self.d {
            q = q.wrapping_add(1);
            r -= self.d;
        }
        (q, r)
    }
    /// Deja en `v` el cociente y devuelve el resto.
    fn divide(&self, v: &mut [u64]) -> u64 {
        let s = self.shift;
        let mut r = match v.last() {
            Some(&top) if s > 0 => top >> (64 - s),
            _ => 0,
        };
        for i in (0..v.len()).rev() {
            let low = if s == 0 { v[i] } else { v[i] << s | if i > 0 { v[i - 1] >> (64 - s) } else { 0 } };
            let (q, rest) = self.step(r, low);
            (v[i], r) = (q, rest);
        }
        r >> s
    }
}

fn negate(v: &mut [u64]) {
    let mut c = true;
    for x in v {
        let (n, o) = (!*x).overflowing_add(u64::from(c));
        *x = n;
        c = o;
    }
}
/// Desplaza `v` a la izquierda `s < 64` bits sobre `out`, que tiene al menos un limb mas.
fn shift_into(out: &mut [u64], v: &[u64], s: u32) {
    let mut carry = 0;
    for (d, &x) in out.iter_mut().zip(v) {
        *d = x << s | carry;
        carry = if s == 0 { 0 } else { x >> (64 - s) };
    }
    out[v.len()] = carry;
}

impl Big {
    pub fn new(neg: bool, mag: Vec<u64>) -> Big {
        Big::signed(neg, Mag::from_vec(mag))
    }
    #[inline]
    fn signed(neg: bool, mag: Mag) -> Big {
        Big { neg: neg && !mag.is_empty(), mag }
    }
    pub fn from_u64(n: u64) -> Big {
        Big::signed(false, Mag::from_slice(&[n]))
    }
    pub fn from_i64(n: i64) -> Big {
        Big::signed(n < 0, Mag::from_slice(&[n.unsigned_abs()]))
    }
    pub fn from_i128(n: i128) -> Big {
        let m = n.unsigned_abs();
        Big::signed(n < 0, Mag::from_slice(&[m as u64, (m >> 64) as u64]))
    }
    /// None si no cabe.
    pub fn to_i128(&self) -> Option<i128> {
        if self.mag.len() > 2 {
            return None;
        }
        let m = u128::from(limb(&self.mag, 0)) | u128::from(limb(&self.mag, 1)) << 64;
        let v = i128::try_from(m).ok()?;
        Some(if self.neg { -v } else { v })
    }
    /// `n` debe ser entero.
    pub fn from_f64(n: f64) -> Big {
        let b = n.abs().to_bits();
        let exp = (b >> 52) as i32 - 1075;
        let m = Big::from_u64((b & ((1 << 52) - 1)) | 1 << 52);
        let mut r = if exp >= 0 {
            m.shl(exp as usize)
        } else if exp > -64 {
            m.shr(-exp as usize)
        } else {
            Big::default()
        };
        r.neg = n < 0.0 && !r.is_zero();
        r
    }
    pub fn is_zero(&self) -> bool {
        self.mag.is_empty()
    }
    pub fn bits(&self) -> usize {
        self.mag.last().map_or(0, |t| self.mag.len() * 64 - t.leading_zeros() as usize)
    }
    pub fn to_f64(&self) -> f64 {
        let n = self.bits();
        if n > 1024 {
            return if self.neg { f64::NEG_INFINITY } else { f64::INFINITY };
        }
        let v = if n <= 64 {
            self.low64() as f64
        } else {
            let sh = n - 64;
            let mut m = Big { neg: false, mag: self.mag.clone() }.shr(sh).low64();
            // Con el bit pegajoso, el cast de 64 bits redondea bien.
            if self.low_bits_nonzero(sh) {
                m |= 1;
            }
            m as f64 * 2f64.powi(sh as i32)
        };
        if self.neg { -v } else { v }
    }
    fn low_bits_nonzero(&self, n: usize) -> bool {
        let (w, b) = (n / 64, n % 64);
        self.mag[..w].iter().any(|&x| x != 0) || (b > 0 && self.mag[w] & ((1 << b) - 1) != 0)
    }
    fn low64(&self) -> u64 {
        limb(&self.mag, 0)
    }
    /// Valor modulo 2^64 en complemento a dos.
    pub fn wrap64(&self) -> u64 {
        if self.neg { self.low64().wrapping_neg() } else { self.low64() }
    }
    pub fn neg(&self) -> Big {
        Big { neg: !self.neg && !self.is_zero(), mag: self.mag.clone() }
    }
    pub fn add(&self, o: &Big) -> Big {
        self.add_signed(o, o.neg)
    }
    pub fn sub(&self, o: &Big) -> Big {
        self.add_signed(o, !o.neg && !o.is_zero())
    }
    /// `self` mas la magnitud de `o` con el signo `neg`.
    fn add_signed(&self, o: &Big, neg: bool) -> Big {
        if self.neg == neg {
            return Big::signed(neg, add_mag(&self.mag, &o.mag));
        }
        match cmp_mag(&self.mag, &o.mag) {
            Ordering::Equal => Big::default(),
            Ordering::Greater => Big::signed(self.neg, sub_mag(&self.mag, &o.mag)),
            Ordering::Less => Big::signed(neg, sub_mag(&o.mag, &self.mag)),
        }
    }
    pub fn mul(&self, o: &Big) -> Big {
        if self.is_zero() || o.is_zero() {
            return Big::default();
        }
        let (a, b): (&[u64], &[u64]) = (&self.mag, &o.mag);
        let mag = Mag::build(a.len() + b.len(), |out| {
            for (i, &x) in a.iter().enumerate() {
                let mut c = 0;
                for (d, &y) in out[i..].iter_mut().zip(b) {
                    let p = u128::from(x) * u128::from(y) + u128::from(*d) + u128::from(c);
                    *d = p as u64;
                    c = (p >> 64) as u64;
                }
                out[i + b.len()] = c;
            }
        });
        Big::signed(self.neg != o.neg, mag)
    }
    /// Cociente truncado y resto con el signo del dividendo. `o` no puede ser cero.
    pub fn div_rem(&self, o: &Big) -> (Big, Big) {
        if cmp_mag(&self.mag, &o.mag) == Ordering::Less {
            return (Big::default(), self.clone());
        }
        let negative = self.neg != o.neg;
        let n = o.mag.len();
        if n == 1 {
            let divisor = Divisor::new(o.mag[0]);
            let mut r = 0;
            let q = Mag::build(self.mag.len(), |q| {
                q.copy_from_slice(&self.mag);
                r = divisor.divide(q);
            });
            return (Big::signed(negative, q), Big::signed(self.neg, Mag::from_slice(&[r])));
        }
        // Algoritmo D de Knuth, con el divisor desplazado hasta ocupar el bit alto.
        let shift = o.mag[n - 1].leading_zeros();
        let len = self.mag.len() + 1;
        let (mut small, mut large);
        let work: &mut [u64] = if len + n < 2 * SCRATCH {
            small = [0; 2 * SCRATCH];
            &mut small[..len + n + 1]
        } else {
            large = vec![0; len + n + 1];
            &mut large
        };
        let (u, v) = work.split_at_mut(len);
        shift_into(u, &self.mag, shift);
        shift_into(v, &o.mag, shift);
        let v = &v[..n];
        let top = Divisor::new(v[n - 1]);
        let next = v[n - 2];
        let q = Mag::build(len - n, |q| {
            for j in (0..len - n).rev() {
                let (high, mid, low) = (u[j + n], u[j + n - 1], u[j + n - 2]);
                // Estimacion del limb con los dos de arriba, afinada con el tercero.
                let (mut qh, mut rh) = if high >= top.d {
                    let (r, over) = mid.overflowing_add(top.d);
                    (u64::MAX, (!over).then_some(r))
                } else {
                    let (q, r) = top.step(high, mid);
                    (q, Some(r))
                };
                while let Some(r) = rh {
                    if u128::from(qh) * u128::from(next) <= (u128::from(r) << 64 | u128::from(low)) {
                        break;
                    }
                    qh -= 1;
                    let (r, over) = r.overflowing_add(top.d);
                    rh = (!over).then_some(r);
                }
                let mut carry = 0u64;
                for (x, &y) in u[j..j + n].iter_mut().zip(v) {
                    let p = u128::from(qh) * u128::from(y) + u128::from(carry);
                    let (t, borrow) = x.overflowing_sub(p as u64);
                    *x = t;
                    carry = (p >> 64) as u64 + u64::from(borrow);
                }
                let (t, borrow) = u[j + n].overflowing_sub(carry);
                u[j + n] = t;
                if borrow {
                    qh -= 1;
                    let mut c = false;
                    for (x, &y) in u[j..j + n].iter_mut().zip(v) {
                        let (s, c1) = x.overflowing_add(y);
                        let (s, c2) = s.overflowing_add(u64::from(c));
                        (*x, c) = (s, c1 | c2);
                    }
                    u[j + n] = u[j + n].wrapping_add(u64::from(c));
                }
                q[j] = qh;
            }
        });
        let r = Mag::build(n, |r| {
            for (i, d) in r.iter_mut().enumerate() {
                *d = if shift == 0 { u[i] } else { u[i] >> shift | u[i + 1] << (64 - shift) };
            }
        });
        (Big::signed(negative, q), Big::signed(self.neg, r))
    }
    /// None si el resultado excede el limite.
    pub fn pow(&self, mut e: u64) -> Option<Big> {
        let mut r = Big::from_u64(1);
        if self.mag[..] == [1] || self.is_zero() {
            return Some(if e == 0 {
                r
            } else if self.neg && e & 1 == 0 {
                self.neg()
            } else {
                self.clone()
            });
        }
        if e.saturating_mul(self.bits() as u64 - 1) > (MAX_LIMBS * 64) as u64 {
            return None;
        }
        let mut b = self.clone();
        while e > 0 {
            if e & 1 == 1 {
                r = r.mul(&b);
            }
            e >>= 1;
            if e > 0 {
                b = b.mul(&b);
            }
        }
        Some(r)
    }
    /// Desplazamiento de la magnitud a la izquierda.
    pub fn shl(&self, n: usize) -> Big {
        if self.is_zero() {
            return Big::default();
        }
        let (w, b) = (n / 64, (n % 64) as u32);
        Big::signed(self.neg, Mag::build(w + self.mag.len() + 1, |out| shift_into(&mut out[w..], &self.mag, b)))
    }
    /// Desplazamiento aritmetico a la derecha (redondea hacia menos infinito).
    pub fn shr(&self, n: usize) -> Big {
        let (w, b) = (n / 64, n % 64);
        if w >= self.mag.len() {
            return if self.neg { Big::from_i64(-1) } else { Big::default() };
        }
        let lost = self.neg && self.low_bits_nonzero(n);
        let mag = Mag::build(self.mag.len() - w, |out| {
            for (i, d) in out.iter_mut().enumerate() {
                let (low, high) = (self.mag[w + i], limb(&self.mag, w + i + 1));
                *d = if b == 0 { low } else { low >> b | high << (64 - b) };
            }
        });
        let r = Big::signed(self.neg, mag);
        if lost { r.sub(&Big::from_u64(1)) } else { r }
    }
    fn twos(&self, len: usize) -> Vec<u64> {
        let mut v = self.mag.to_vec();
        v.resize(len, 0);
        if self.neg {
            negate(&mut v);
        }
        v
    }
    pub fn bitop(&self, o: &Big, f: impl Fn(u64, u64) -> u64) -> Big {
        // Sin signos no hace falta el complemento a dos: lo que a un numero le falta son ceros.
        if !self.neg && !o.neg && f(0, 0) == 0 {
            let len = self.mag.len().max(o.mag.len());
            let mag = Mag::build(len, |out| {
                for (i, d) in out.iter_mut().enumerate() {
                    *d = f(limb(&self.mag, i), limb(&o.mag, i));
                }
            });
            return Big::signed(false, mag);
        }
        let len = self.mag.len().max(o.mag.len()) + 1;
        let (a, b) = (self.twos(len), o.twos(len));
        let mut v: Vec<u64> = a.iter().zip(&b).map(|(&x, &y)| f(x, y)).collect();
        let neg = v.last().is_some_and(|&t| t >> 63 == 1);
        if neg {
            negate(&mut v);
        }
        Big::new(neg, v)
    }
    pub fn as_uint_n(&self, n: usize) -> Big {
        if !self.neg && self.bits() <= n {
            return self.clone();
        }
        let len = n.div_ceil(64);
        let mask = if n.is_multiple_of(64) { u64::MAX } else { (1 << (n % 64)) - 1 };
        let mag = Mag::build(len, |out| {
            // En negativo, el complemento a dos: se niegan los bits y se suma uno.
            let mut carry = self.neg;
            for (i, d) in out.iter_mut().enumerate() {
                let x = limb(&self.mag, i);
                (*d, carry) = if self.neg { (!x).overflowing_add(u64::from(carry)) } else { (x, false) };
            }
            if let Some(top) = out.last_mut() {
                *top &= mask;
            }
        });
        Big::signed(false, mag)
    }
    pub fn as_int_n(&self, n: usize) -> Big {
        if n == 0 {
            return Big::default();
        }
        if self.bits() < n {
            return self.clone();
        }
        let u = self.as_uint_n(n);
        if u.bits() == n { u.sub(&Big::from_u64(1).shl(n)) } else { u }
    }
    pub fn cmp(&self, o: &Big) -> Ordering {
        match (self.neg, o.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => cmp_mag(&self.mag, &o.mag),
            (true, true) => cmp_mag(&o.mag, &self.mag),
        }
    }
    /// Compara con un f64 que no sea NaN.
    pub fn cmp_f64(&self, n: f64) -> Ordering {
        if n.is_infinite() {
            return if n > 0.0 { Ordering::Less } else { Ordering::Greater };
        }
        let t = n.trunc();
        self.cmp(&Big::from_f64(t)).then_with(|| t.partial_cmp(&n).unwrap_or(Ordering::Equal))
    }
    /// Digitos sin signo; None si esta vacio, hay digitos invalidos o es demasiado grande.
    pub fn parse(digits: &[u8], radix: u32) -> Option<Big> {
        if digits.is_empty() || digits.len() > MAX_LIMBS * 16 {
            return None;
        }
        if radix.is_power_of_two() {
            return Big::parse_bits(digits, radix);
        }
        // Lo que cabe en 64 bits, de una vez.
        if radix == 10 && digits.len() <= 19 {
            let value = digits.iter().try_fold(0u64, |v, &c| Some(v * 10 + u64::from((c as char).to_digit(10)?)))?;
            return Some(Big::from_u64(value));
        }
        // Se agrupan digitos por limb para reducir el coste.
        let mut mag: Vec<u64> = Vec::with_capacity(digits.len() * (radix.ilog2() as usize + 1) / 64 + 1);
        let (mut acc, mut mul) = (0u64, 1u64);
        for &c in digits {
            let d = (c as char).to_digit(radix)?;
            if mul > u64::MAX / u64::from(radix) {
                mul_small(&mut mag, mul, acc);
                (acc, mul) = (0, 1);
            }
            acc = acc * u64::from(radix) + u64::from(d);
            mul *= u64::from(radix);
        }
        mul_small(&mut mag, mul, acc);
        Some(Big::new(false, mag))
    }
    /// En una base potencia de dos cada cifra son unos bits: se colocan sin multiplicar.
    fn parse_bits(digits: &[u8], radix: u32) -> Option<Big> {
        let width = radix.trailing_zeros() as usize;
        let mut mag = vec![0u64; (digits.len() * width).div_ceil(64)];
        for (k, &c) in digits.iter().rev().enumerate() {
            let d = u64::from((c as char).to_digit(radix)?);
            let (word, off) = (k * width / 64, k * width % 64);
            mag[word] |= d << off;
            if off + width > 64 {
                mag[word + 1] |= d >> (64 - off);
            }
        }
        Some(Big::new(false, mag))
    }
    /// Lo contrario de [`Big::parse_bits`].
    fn bits_string(&self, radix: u32) -> String {
        let width = radix.trailing_zeros() as usize;
        let digits = self.bits().div_ceil(width);
        let mut out = Vec::with_capacity(digits + 1);
        if self.neg {
            out.push(b'-');
        }
        for k in (0..digits).rev() {
            let (word, off) = (k * width / 64, k * width % 64);
            let mut d = self.mag[word] >> off;
            if off + width > 64 {
                d |= limb(&self.mag, word + 1) << (64 - off);
            }
            out.push(crate::numconv::digit_char(d as u32 & (radix - 1)) as u8);
        }
        String::from_utf8(out).unwrap_or_default()
    }
    pub fn to_string_radix(&self, radix: u32) -> String {
        if self.is_zero() {
            return "0".into();
        }
        if radix.is_power_of_two() {
            return self.bits_string(radix);
        }
        let mut out: Vec<u8> = Vec::with_capacity(self.mag.len() * 64 / radix.ilog2() as usize + 2);
        // La mayor potencia de la base que cabe en un limb: cada division saca esas cifras.
        let (mut chunk, mut n) = (u64::from(radix), 1);
        while let Some(next) = chunk.checked_mul(u64::from(radix)) {
            chunk = next;
            n += 1;
        }
        let divisor = Divisor::new(chunk);
        let (mut small, mut large);
        let mut v: &mut [u64] = if self.mag.len() <= SCRATCH {
            small = [0; SCRATCH];
            &mut small[..self.mag.len()]
        } else {
            large = vec![0; self.mag.len()];
            &mut large
        };
        v.copy_from_slice(&self.mag);
        while !v.is_empty() {
            // El ultimo limb ya es menor que la potencia: no hace falta dividir.
            let mut r = if v.len() == 1 && v[0] < chunk { std::mem::take(&mut v[0]) } else { divisor.divide(v) };
            let len = used(v);
            v = &mut v[..len];
            for _ in 0..n {
                if v.is_empty() && r == 0 {
                    break;
                }
                out.push(crate::numconv::digit_char((r % u64::from(radix)) as u32) as u8);
                r /= u64::from(radix);
            }
        }
        if self.neg {
            out.push(b'-');
        }
        out.reverse();
        String::from_utf8(out).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Random(u64);
    impl Random {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        /// Numeros de 0 a `max` limbs, con muchos limbs extremos para forzar acarreos y las
        /// correcciones de la division.
        fn big(&mut self, max: u64) -> Big {
            let n = self.next() % (max + 1);
            let limbs = (0..n)
                .map(|_| match self.next() % 6 {
                    0 => u64::MAX,
                    1 => 0,
                    2 => 1 << 63,
                    3 => self.next() % 4,
                    _ => self.next(),
                })
                .collect();
            Big::new(self.next() & 1 == 1, limbs)
        }
    }

    #[test]
    fn small_values_match_i128() {
        let mut r = Random(0x243F_6A88_85A3_08D3);
        for _ in 0..20_000 {
            let x = i128::from(r.next() as i64) >> (r.next() % 63);
            let y = i128::from(r.next() as i64) >> (r.next() % 63);
            let (a, b) = (Big::from_i128(x), Big::from_i128(y));
            assert_eq!(a.add(&b).to_i128(), Some(x + y));
            assert_eq!(a.sub(&b).to_i128(), Some(x - y));
            assert_eq!(a.mul(&b).to_i128(), Some(x * y));
            if y != 0 {
                let (q, rest) = a.div_rem(&b);
                assert_eq!((q.to_i128(), rest.to_i128()), (Some(x / y), Some(x % y)), "{x} {y}");
            }
            let s = r.next() % 60;
            assert_eq!(a.shl(s as usize).to_i128(), Some(x << s));
            assert_eq!(a.shr(s as usize).to_i128(), Some(x >> s));
            assert_eq!(a.bitop(&b, |p, q| p & q).to_i128(), Some(x & y));
            assert_eq!(a.bitop(&b, |p, q| p | q).to_i128(), Some(x | y));
            assert_eq!(a.bitop(&b, |p, q| p ^ q).to_i128(), Some(x ^ y));
            let n = (r.next() % 100 + 1) as usize;
            assert_eq!(a.as_uint_n(n).to_i128(), Some(x & ((1 << n) - 1)), "{x} {n}");
            assert_eq!(a.as_int_n(n).to_i128(), Some(x << (128 - n) >> (128 - n)), "{x} {n}");
            assert_eq!(a.cmp(&b), x.cmp(&y));
            assert_eq!(a.to_string_radix(10), x.to_string());
        }
    }

    /// Cifras de una en una: la referencia de `to_string_radix`.
    fn slow_string(a: &Big, radix: u32) -> String {
        let (ten, zero) = (Big::from_u64(radix.into()), Big::default());
        let mut v = Big { neg: false, mag: a.mag.clone() };
        let mut out = Vec::new();
        while v != zero {
            let (q, r) = v.div_rem(&ten);
            out.push(char::from_digit(r.low64() as u32, radix).unwrap());
            v = q;
        }
        if a.neg {
            out.push('-');
        }
        if out.is_empty() {
            out.push('0');
        }
        out.iter().rev().collect()
    }

    #[test]
    fn large_values_hold_their_identities() {
        let mut r = Random(0x1319_8A2E_0370_7344);
        for i in 0..6_000 {
            let size = [3, 5, 9, 24][i % 4];
            let (a, b) = (r.big(size), r.big(size));
            assert_eq!(a.add(&b).sub(&b), a);
            assert_eq!(a.sub(&b).add(&b), a);
            assert_eq!(a.mul(&b), b.mul(&a));
            assert_eq!(a.add(&b).mul(&a), a.mul(&a).add(&b.mul(&a)));
            if !b.is_zero() {
                let (q, rest) = a.div_rem(&b);
                assert_eq!(q.mul(&b).add(&rest), a, "{a:?} / {b:?}");
                assert_eq!(cmp_mag(&rest.mag, &b.mag), Ordering::Less, "{a:?} / {b:?}");
                assert!(rest.is_zero() || rest.neg == a.neg);
            }
            let s = (r.next() % 200) as usize;
            assert_eq!(a.shl(s).shr(s), a);
            assert_eq!(a.shl(s), a.mul(&Big::from_u64(2).pow(s as u64).unwrap()));
            for radix in [2, 7, 10, 16, 32, 36] {
                let text = a.to_string_radix(radix);
                if i % 20 == 0 {
                    assert_eq!(text, slow_string(&a, radix));
                }
                let (neg, digits) = text.strip_prefix('-').map_or((false, &text[..]), |d| (true, d));
                assert_eq!(Big::new(neg, Big::parse(digits.as_bytes(), radix).unwrap().mag.to_vec()), a, "{radix}");
            }
        }
    }

    /// Hasta 256 bits no se reserva memoria aparte.
    #[test]
    fn small_magnitudes_stay_inline() {
        let top = Big::from_u64(1).shl(256).sub(&Big::from_u64(1));
        assert_eq!(top.bits(), 256);
        for v in [top.clone(), top.mul(&Big::from_u64(1)), top.shr(1), top.as_uint_n(255), top.div_rem(&Big::from_u64(3)).0] {
            assert_eq!(v.mag.heap_bytes(), 0, "{v:?}");
        }
        // Lo que piden la suma y el producto modular de 256 bits: el acarreo y los 512 bits.
        let p = top.sub(&Big::from_u64(976));
        for v in [top.add(&top), Big::from_u64(1).shl(256), top.mul(&top), top.mul(&top).div_rem(&p).1] {
            assert_eq!(v.mag.heap_bytes(), 0, "{v:?}");
        }
        assert_eq!(Big::from_u64(1).shl(512).mag.heap_bytes(), 72);
    }
}
