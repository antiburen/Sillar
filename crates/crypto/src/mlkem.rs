//! ML-KEM-768 (FIPS 203) en Rust seguro: la mitad poscuantica del grupo `X25519MLKEM768` de TLS.
//!
//! Lo secreto va en tiempo constante: sin ramas ni indices que dependan de ello, sin `/` ni `%`
//! (reducir y comprimir son multiplicaciones y desplazamientos) y con comparacion y seleccion por
//! mascaras. Las unicas ramas sobre datos son sobre lo publico: la comprobacion de la clave de
//! encapsulado y el muestreo por rechazo de la matriz. Claves, semillas y polinomios se borran al
//! soltarse (las copias que haga el compilador en la pila o en registros quedan fuera de alcance).

use crate::keccak::{self, Keccak};
use crate::{Error, wipe};
use std::hint::black_box;

const N: usize = 256;
const Q: u16 = 3329;
/// Dimension del modulo y compresion del cifrado (FIPS 203, 8, tabla 2); eta1 y eta2 son 2.
const K: usize = 3;
const DU: u32 = 10;
const DV: u32 = 4;
/// Bytes de un polinomio con 12 bits por coeficiente.
const POLY_BYTES: usize = 384;
/// Bytes de cada polinomio de `u` y de `v` en el cifrado.
const U_BYTES: usize = 32 * DU as usize;
const V_BYTES: usize = 32 * DV as usize;
const DK_PKE_LEN: usize = K * POLY_BYTES;

/// Longitud de la clave de encapsulado (publica).
pub const EK_LEN: usize = K * POLY_BYTES + 32;
/// Longitud de la clave de desencapsulado (privada) en el formato de la norma.
pub const DK_LEN: usize = DK_PKE_LEN + EK_LEN + 64;
/// Longitud del cifrado.
pub const CT_LEN: usize = K * U_BYTES + V_BYTES;
/// Longitud del secreto compartido.
pub const SS_LEN: usize = 32;

/// Polinomio con coeficientes en [0, q).
struct Poly([u16; N]);

impl Poly {
    const ZERO: Poly = Poly([0; N]);
}

impl Drop for Poly {
    fn drop(&mut self) {
        self.0 = [0; N];
        black_box(&self.0);
    }
}

// ---- Aritmetica modulo q ----

/// `x mod q` para `x < 2q`.
fn sub_q(x: u16) -> u16 {
    let y = x.wrapping_sub(Q);
    y.wrapping_add(Q & 0u16.wrapping_sub(y >> 15))
}

/// `floor(2^36 / q)`.
const BARRETT: u64 = (1 << 36) / Q as u64;

/// `x mod q` (Barrett): el cociente estimado se queda corto en uno como mucho.
fn reduce(x: u32) -> u16 {
    let t = ((u64::from(x) * BARRETT) >> 36) as u32;
    sub_q((x - t * u32::from(Q)) as u16)
}

fn mul(a: u16, b: u16) -> u16 {
    reduce(u32::from(a) * u32::from(b))
}

/// Potencias de 17, la raiz 256-esima de la unidad (FIPS 203, 4.3): `17^(scale * BitRev7(i) + add)`.
/// Se calculan al compilar.
const fn roots(scale: u32, add: u32) -> [u16; 128] {
    let mut out = [0u16; 128];
    let mut i = 0;
    while i < 128 {
        let e = scale * ((i as u32).reverse_bits() >> 25) + add;
        let mut r = 1u32;
        let mut j = 0;
        while j < e {
            r = r * 17 % Q as u32;
            j += 1;
        }
        out[i] = r as u16;
        i += 1;
    }
    out
}

const ZETAS: [u16; 128] = roots(1, 0);
const GAMMAS: [u16; 128] = roots(2, 1);

/// NTT (algoritmo 9).
fn ntt(f: &mut Poly) {
    let mut i = 1;
    let mut len = 128;
    while len >= 2 {
        for start in (0..N).step_by(2 * len) {
            let zeta = ZETAS[i];
            i += 1;
            for j in start..start + len {
                let t = mul(zeta, f.0[j + len]);
                f.0[j + len] = sub_q(f.0[j] + Q - t);
                f.0[j] = sub_q(f.0[j] + t);
            }
        }
        len /= 2;
    }
}

/// NTT inversa (algoritmo 10).
fn ntt_inverse(f: &mut Poly) {
    let mut i = 127;
    let mut len = 2;
    while len <= 128 {
        for start in (0..N).step_by(2 * len) {
            let zeta = ZETAS[i];
            i -= 1;
            for j in start..start + len {
                let t = f.0[j];
                f.0[j] = sub_q(t + f.0[j + len]);
                f.0[j + len] = mul(zeta, f.0[j + len] + Q - t);
            }
        }
        len *= 2;
    }
    // 3303 = 128^-1 mod q.
    for c in &mut f.0 {
        *c = mul(*c, 3303);
    }
}

/// `h += f * g` en el dominio de la NTT (algoritmos 11 y 12).
fn mul_add(h: &mut Poly, f: &Poly, g: &Poly) {
    for (i, gamma) in GAMMAS.iter().enumerate() {
        let (a0, a1) = (u32::from(f.0[2 * i]), u32::from(f.0[2 * i + 1]));
        let (b0, b1) = (u32::from(g.0[2 * i]), u32::from(g.0[2 * i + 1]));
        let c0 = reduce(a0 * b0 + u32::from(reduce(a1 * b1)) * u32::from(*gamma));
        let c1 = reduce(a0 * b1 + a1 * b0);
        h.0[2 * i] = sub_q(h.0[2 * i] + c0);
        h.0[2 * i + 1] = sub_q(h.0[2 * i + 1] + c1);
    }
}

fn add(h: &mut Poly, f: &Poly) {
    for (a, b) in h.0.iter_mut().zip(&f.0) {
        *a = sub_q(*a + b);
    }
}

// ---- Compresion y bytes (FIPS 203, 4.2.1) ----

/// `ceil(2^36 / q)`: `(n * DIV_Q) >> 36` es `floor(n / q)` exacto para `n` menor que 41 millones.
const DIV_Q: u64 = (1 << 36) / Q as u64 + 1;

/// `Compress_d(x) = round(2^d * x / q) mod 2^d`, sin dividir: una division por q de un secreto tarda
/// segun su valor (KyberSlash).
fn compress_one(x: u16, d: u32) -> u16 {
    let n = (u64::from(x) << d) + u64::from(Q / 2);
    (((n * DIV_Q) >> 36) as u16) & ((1 << d) - 1)
}

/// `Decompress_d(y) = round(q * y / 2^d)`.
fn decompress_one(y: u16, d: u32) -> u16 {
    ((u32::from(y) * u32::from(Q) + (1 << (d - 1))) >> d) as u16
}

fn compress(f: &mut Poly, d: u32) {
    for c in &mut f.0 {
        *c = compress_one(*c, d);
    }
}

fn decompress(f: &mut Poly, d: u32) {
    for c in &mut f.0 {
        *c = decompress_one(*c, d);
    }
}

/// `ByteEncode_d` (algoritmo 5) en `out`, de `32 * d` bytes. Solo las posiciones deciden las ramas.
fn encode(f: &Poly, d: u32, out: &mut [u8]) {
    let (mut acc, mut bits) = (0u32, 0);
    let mut out = out.iter_mut();
    for &c in &f.0 {
        acc |= u32::from(c) << bits;
        bits += d;
        while bits >= 8 {
            if let Some(b) = out.next() {
                *b = acc as u8;
            }
            acc >>= 8;
            bits -= 8;
        }
    }
}

/// `ByteDecode_d` (algoritmo 6) de `32 * d` bytes. Con `d = 12`, modulo q.
fn decode(data: &[u8], d: u32, out: &mut Poly) {
    let (mut acc, mut bits) = (0u32, 0);
    let mut data = data.iter();
    for c in &mut out.0 {
        while bits < d {
            acc |= u32::from(data.next().copied().unwrap_or(0)) << bits;
            bits += 8;
        }
        let v = (acc & ((1 << d) - 1)) as u16;
        *c = if d == 12 { sub_q(v) } else { v };
        acc >>= d;
        bits -= d;
    }
}

/// `Decompress_1(ByteDecode_1(m))`: cada bit del mensaje, 0 o (q + 1) / 2.
fn message(m: &[u8; 32], out: &mut Poly) {
    for (i, c) in out.0.iter_mut().enumerate() {
        // Sin `black_box` el compilador puede convertir la mascara en una rama sobre el bit.
        let mask = black_box(0u16.wrapping_sub(u16::from((m[i / 8] >> (i % 8)) & 1)));
        *c = mask & Q.div_ceil(2);
    }
}

// ---- Muestreo (FIPS 203, 4.2.2) ----

/// `SampleNTT(rho || a || b)` (algoritmo 7): un elemento de la matriz publica, por rechazo.
fn sample_ntt(rho: &[u8], a: u8, b: u8, out: &mut Poly) {
    let mut x = Keccak::shake128();
    x.absorb(rho);
    x.absorb(&[a, b]);
    let mut x = x.finish();
    // Un bloque de SHAKE128 son 168 bytes: 56 ternas, sin restos.
    let mut block = [0u8; 168];
    let mut n = 0;
    while n < N {
        x.squeeze(&mut block);
        for c in block.as_chunks::<3>().0 {
            let d1 = u16::from(c[0]) | (u16::from(c[1] & 15) << 8);
            let d2 = u16::from(c[1] >> 4) | (u16::from(c[2]) << 4);
            for d in [d1, d2] {
                if d < Q && n < N {
                    out.0[n] = d;
                    n += 1;
                }
            }
        }
    }
}

/// `SamplePolyCBD_2(PRF_2(seed, n))` (algoritmo 8): cada coeficiente, dos bits menos otros dos.
fn sample_cbd(seed: &[u8], n: usize, out: &mut Poly) {
    let mut buf = [0u8; 128];
    keccak::shake256(&[seed, &[n as u8]], &mut buf);
    for (pair, &b) in out.0.as_chunks_mut::<2>().0.iter_mut().zip(&buf) {
        let d = (b & 0x55) + ((b >> 1) & 0x55);
        pair[0] = sub_q(u16::from(d & 3) + Q - u16::from((d >> 2) & 3));
        pair[1] = sub_q(u16::from((d >> 4) & 3) + Q - u16::from(d >> 6));
    }
    wipe(&mut buf);
}

/// Vector secreto ya en el dominio de la NTT, con contadores de `PRF` a partir de 0.
fn secret_vector(seed: &[u8]) -> [Poly; K] {
    let mut v = [Poly::ZERO; K];
    for (i, p) in v.iter_mut().enumerate() {
        sample_cbd(seed, i, p);
        ntt(p);
    }
    v
}

// ---- K-PKE (FIPS 203, 5) ----

/// `K-PKE.KeyGen(d)` (algoritmo 13): escribe `ek` (`EK_LEN`) y la clave de descifrado (`DK_PKE_LEN`).
fn pke_keygen(d: &[u8], ek: &mut [u8], dk: &mut [u8]) {
    let mut g = keccak::sha3_512(&[d, &[K as u8]]);
    let (rho, sigma) = g.split_at(32);
    let s = secret_vector(sigma);
    let (mut a, mut t) = (Poly::ZERO, Poly::ZERO);
    for (i, out) in ek[..DK_PKE_LEN].as_chunks_mut::<POLY_BYTES>().0.iter_mut().enumerate() {
        // t = A * s + e, y e empieza en el contador K.
        sample_cbd(sigma, K + i, &mut t);
        ntt(&mut t);
        for (j, sj) in s.iter().enumerate() {
            sample_ntt(rho, j as u8, i as u8, &mut a);
            mul_add(&mut t, &a, sj);
        }
        encode(&t, 12, out);
    }
    ek[DK_PKE_LEN..].copy_from_slice(rho);
    for (p, out) in s.iter().zip(dk.as_chunks_mut::<POLY_BYTES>().0) {
        encode(p, 12, out);
    }
    wipe(&mut g);
}

/// `K-PKE.Encrypt(ek, m, r)` (algoritmo 14).
fn pke_encrypt(ek: &[u8], m: &[u8; 32], r: &[u8], ct: &mut [u8; CT_LEN]) {
    let (t_bytes, rho) = ek.split_at(DK_PKE_LEN);
    let y = secret_vector(r);
    let (c1, c2) = ct.split_at_mut(K * U_BYTES);
    let (mut a, mut e) = (Poly::ZERO, Poly::ZERO);
    for (i, out) in c1.as_chunks_mut::<U_BYTES>().0.iter_mut().enumerate() {
        // u = A^T * y + e1.
        let mut u = Poly::ZERO;
        for (j, yj) in y.iter().enumerate() {
            sample_ntt(rho, i as u8, j as u8, &mut a);
            mul_add(&mut u, &a, yj);
        }
        ntt_inverse(&mut u);
        sample_cbd(r, K + i, &mut e);
        add(&mut u, &e);
        compress(&mut u, DU);
        encode(&u, DU, out);
    }
    // v = t^T * y + e2 + mu.
    let (mut v, mut t) = (Poly::ZERO, Poly::ZERO);
    for (yj, b) in y.iter().zip(t_bytes.as_chunks::<POLY_BYTES>().0) {
        decode(b, 12, &mut t);
        mul_add(&mut v, &t, yj);
    }
    ntt_inverse(&mut v);
    sample_cbd(r, 2 * K, &mut e);
    add(&mut v, &e);
    message(m, &mut e);
    add(&mut v, &e);
    compress(&mut v, DV);
    encode(&v, DV, c2);
}

/// `K-PKE.Decrypt(dk, c)` (algoritmo 15).
fn pke_decrypt(dk: &[u8], ct: &[u8; CT_LEN], m: &mut [u8; 32]) {
    let (c1, c2) = ct.split_at(K * U_BYTES);
    let (mut w, mut u, mut s) = (Poly::ZERO, Poly::ZERO, Poly::ZERO);
    for (b, sb) in c1.as_chunks::<U_BYTES>().0.iter().zip(dk.as_chunks::<POLY_BYTES>().0) {
        decode(b, DU, &mut u);
        decompress(&mut u, DU);
        ntt(&mut u);
        decode(sb, 12, &mut s);
        mul_add(&mut w, &s, &u);
    }
    ntt_inverse(&mut w);
    let mut v = Poly::ZERO;
    decode(c2, DV, &mut v);
    decompress(&mut v, DV);
    for (w, v) in w.0.iter_mut().zip(&v.0) {
        *w = sub_q(v + Q - *w);
    }
    compress(&mut w, 1);
    encode(&w, 1, m);
}

// ---- ML-KEM (FIPS 203, 6 y 7) ----

/// Secreto compartido; se borra al soltarse.
pub struct SharedSecret([u8; SS_LEN]);

impl SharedSecret {
    pub fn as_bytes(&self) -> &[u8; SS_LEN] {
        &self.0
    }
}

impl Drop for SharedSecret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Clave de desencapsulado: `dk_pke || ek || H(ek) || z`. Se borra al soltarse.
pub struct DecapsKey(Box<[u8; DK_LEN]>);

impl Drop for DecapsKey {
    fn drop(&mut self) {
        wipe(&mut self.0[..]);
    }
}

/// `0xff` si los dos cifrados son iguales y `0` si no, sin ramas.
fn equal_mask(a: &[u8; CT_LEN], b: &[u8; CT_LEN]) -> u8 {
    let mut d = 0u8;
    for (x, y) in a.iter().zip(b) {
        d |= x ^ y;
    }
    black_box((u16::from(black_box(d)).wrapping_sub(1) >> 8) as u8)
}

impl DecapsKey {
    /// Como [`Self::de_semilla`], para pruebas con vectores: el producto solo genera con azar del sistema.
    #[cfg(any(test, feature = "pruebas"))]
    pub fn from_seed(seed: &[u8; 64]) -> (DecapsKey, [u8; EK_LEN]) {
        DecapsKey::de_semilla(seed)
    }

    /// `ML-KEM.KeyGen_internal(d, z)` (algoritmo 16) con la semilla `d || z`. Devuelve tambien la
    /// clave de encapsulado.
    fn de_semilla(seed: &[u8; 64]) -> (DecapsKey, [u8; EK_LEN]) {
        let (d, z) = seed.split_at(32);
        let mut dk = Box::new([0u8; DK_LEN]);
        let mut ek = [0u8; EK_LEN];
        let (dk_pke, rest) = dk.split_at_mut(DK_PKE_LEN);
        pke_keygen(d, &mut ek, dk_pke);
        let (ek_copy, rest) = rest.split_at_mut(EK_LEN);
        ek_copy.copy_from_slice(&ek);
        let (h, z_copy) = rest.split_at_mut(32);
        h.copy_from_slice(&keccak::sha3_256(&[&ek]));
        z_copy.copy_from_slice(z);
        (DecapsKey(dk), ek)
    }

    /// Clave en el formato de la norma, con las comprobaciones de FIPS 203, 7.3: la longitud y que el
    /// resumen guardado sea el de la clave de encapsulado que lleva dentro.
    pub fn from_bytes(data: &[u8]) -> Result<DecapsKey, Error> {
        if data.len() != DK_LEN {
            return Err(Error::Data("ML-KEM decapsulation key has the wrong length"));
        }
        let h = keccak::sha3_256(&[&data[DK_PKE_LEN..DK_PKE_LEN + EK_LEN]]);
        if !crate::ct_eq(&h, &data[DK_PKE_LEN + EK_LEN..DK_PKE_LEN + EK_LEN + 32]) {
            return Err(Error::Data("ML-KEM decapsulation key does not match its hash"));
        }
        let mut dk = Box::new([0u8; DK_LEN]);
        dk.copy_from_slice(data);
        Ok(DecapsKey(dk))
    }

    pub fn as_bytes(&self) -> &[u8; DK_LEN] {
        &self.0
    }

    /// `ML-KEM.Decaps` (algoritmos 18 y 21). Solo falla por la longitud: un cifrado alterado da otro
    /// secreto, sin error (rechazo implicito).
    pub fn decapsulate(&self, ct: &[u8]) -> Result<SharedSecret, Error> {
        let ct: &[u8; CT_LEN] = ct.try_into().map_err(|_| Error::Data("ML-KEM ciphertext has the wrong length"))?;
        let (dk_pke, rest) = self.0.split_at(DK_PKE_LEN);
        let (ek, rest) = rest.split_at(EK_LEN);
        let (h, z) = rest.split_at(32);
        let mut m = [0u8; 32];
        pke_decrypt(dk_pke, ct, &mut m);
        let mut g = keccak::sha3_512(&[&m, h]);
        let mut rejected = [0u8; SS_LEN];
        keccak::shake256(&[z, ct], &mut rejected);
        let mut again = [0u8; CT_LEN];
        pke_encrypt(ek, &m, &g[32..], &mut again);
        let mask = equal_mask(ct, &again);
        let mut k = SharedSecret([0; SS_LEN]);
        for ((k, good), bad) in k.0.iter_mut().zip(&g).zip(&rejected) {
            *k = (good & mask) | (bad & !mask);
        }
        wipe(&mut m);
        wipe(&mut g);
        wipe(&mut rejected);
        wipe(&mut again);
        Ok(k)
    }
}

/// `ML-KEM.KeyGen` (algoritmo 19): par de claves nuevo.
pub fn generate() -> Result<(DecapsKey, [u8; EK_LEN]), Error> {
    let mut seed = [0u8; 64];
    crate::prim::random(&mut seed)?;
    let pair = DecapsKey::de_semilla(&seed);
    wipe(&mut seed);
    Ok(pair)
}

/// Comprobaciones de la clave de encapsulado (FIPS 203, 7.2): longitud y modulo (cada coeficiente
/// menor que q, que es lo mismo que volver a codificarla y obtener los mismos bytes).
fn check_encaps_key(ek: &[u8]) -> Result<(), Error> {
    if ek.len() != EK_LEN {
        return Err(Error::Data("ML-KEM encapsulation key has the wrong length"));
    }
    for c in ek[..DK_PKE_LEN].as_chunks::<3>().0 {
        let d1 = u16::from(c[0]) | (u16::from(c[1] & 15) << 8);
        let d2 = u16::from(c[1] >> 4) | (u16::from(c[2]) << 4);
        if d1 >= Q || d2 >= Q {
            return Err(Error::Data("ML-KEM encapsulation key is not reduced"));
        }
    }
    Ok(())
}

/// `ML-KEM.Encaps` (algoritmo 20): cifrado para quien tiene la privada de `ek` y secreto compartido.
pub fn encapsulate(ek: &[u8]) -> Result<([u8; CT_LEN], SharedSecret), Error> {
    let mut m = [0u8; 32];
    crate::prim::random(&mut m)?;
    let r = encapsular(ek, &m);
    wipe(&mut m);
    r
}

/// `ML-KEM.Encaps_internal` con el azar dado, para pruebas con vectores: fuera de ellas, [`encapsulate`] (un `m`
/// repetido repite el cifrado y el secreto).
#[cfg(any(test, feature = "pruebas"))]
pub fn encapsulate_with(ek: &[u8], m: &[u8; 32]) -> Result<([u8; CT_LEN], SharedSecret), Error> {
    encapsular(ek, m)
}

/// `ML-KEM.Encaps_internal` (algoritmo 17).
fn encapsular(ek: &[u8], m: &[u8; 32]) -> Result<([u8; CT_LEN], SharedSecret), Error> {
    check_encaps_key(ek)?;
    let h = keccak::sha3_256(&[ek]);
    let mut g = keccak::sha3_512(&[m, &h]);
    let mut ct = [0u8; CT_LEN];
    pke_encrypt(ek, m, &g[32..], &mut ct);
    let mut k = SharedSecret([0; SS_LEN]);
    k.0.copy_from_slice(&g[..32]);
    wipe(&mut g);
    Ok((ct, k))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// Bytes de prueba reproducibles a partir de una etiqueta y un numero.
    fn bytes<const L: usize>(label: &str, i: u32) -> [u8; L] {
        let mut out = [0u8; L];
        keccak::shake256(&[label.as_bytes(), &i.to_le_bytes()], &mut out);
        out
    }

    /// FIPS 203, apendice A: los primeros valores de las dos tablas (los negativos, mas q).
    #[test]
    fn tablas_de_raices() {
        assert_eq!(ZETAS[..8], [1, 1729, 2580, 3289, 2642, 630, 1897, 848]);
        assert_eq!(GAMMAS[..6], [17, Q - 17, 2761, Q - 2761, 583, Q - 583]);
    }

    /// Las cuentas sin dividir dan lo mismo que dividiendo, en todas las entradas que pueden llegar.
    #[test]
    fn reducir_y_comprimir_sin_dividir() {
        let q = u32::from(Q);
        for x in (0..2 * q * q).chain([u32::MAX - 1, u32::MAX]) {
            assert_eq!(u32::from(reduce(x)), x % q, "{x}");
        }
        for d in [1, 4, DV, DU] {
            for x in 0..Q {
                let want = (((u32::from(x) << (d + 1)) + q) / (2 * q)) % (1 << d);
                assert_eq!(u32::from(compress_one(x, d)), want, "compress {d} {x}");
            }
            for y in 0..1u16 << d {
                let want = (2 * u32::from(y) * q + (1 << d)) >> (d + 1);
                assert_eq!(u32::from(decompress_one(y, d)), want, "decompress {d} {y}");
                assert_eq!(compress_one(decompress_one(y, d), d), y);
            }
        }
    }

    #[test]
    fn bytes_ida_y_vuelta() {
        for d in [1, DV, DU, 12] {
            let data: [u8; POLY_BYTES] = bytes("bytes", d);
            let data = &data[..32 * d as usize];
            let mut p = Poly::ZERO;
            decode(data, d, &mut p);
            assert!(p.0.iter().all(|&c| c < Q && u32::from(c) < 1 << d.min(12)));
            let mut back = vec![0u8; data.len()];
            encode(&p, d, &mut back);
            // Con 12 bits los valores de q en adelante se reducen: no vuelven los mismos bytes.
            assert_eq!(back == data, d < 12, "{d}");
        }
    }

    #[test]
    fn mascara_de_igualdad() {
        let a: [u8; CT_LEN] = bytes("mascara", 0);
        assert_eq!(equal_mask(&a, &a), 0xff);
        for i in [0, 1, CT_LEN / 2, CT_LEN - 1] {
            for bit in [1, 0x80, 0xff] {
                let mut b = a;
                b[i] ^= bit;
                assert_eq!(equal_mask(&a, &b), 0, "{i} {bit}");
            }
        }
    }

    /// RFC 9935, apendice C.1.2 y C.2: de la semilla 00..3f salen la clave publica y la privada
    /// expandida del RFC (aqui, el SHA3-256 de sus bytes).
    #[test]
    fn vector_rfc_9935() {
        let seed: [u8; 64] = std::array::from_fn(|i| i as u8);
        let (dk, ek) = DecapsKey::from_seed(&seed);
        assert_eq!(hex(&keccak::sha3_256(&[&ek])), "a24e16d8f8f9383a95b77050f4d9fd2f5733eec1d63ef3c23ebf9918173669a7");
        assert_eq!(hex(&keccak::sha3_256(&[dk.as_bytes()])), "1149f17c3c4ac6ab1e3e2d9d8bd0171355ac0fa31bb8855c48ceade874c0864b");
    }

    /// Regresion sin la suite externa: ni es un vector publicado ni lo sustituye. Los valores salieron
    /// de este codigo despues de pasar los 575 casos de Wycheproof.
    #[test]
    fn encapsulado_fijado() {
        let (dk, ek) = DecapsKey::from_seed(&std::array::from_fn(|i| i as u8));
        let (ct, k) = encapsulate_with(&ek, &std::array::from_fn(|i| 0x40 + i as u8)).unwrap();
        assert_eq!(hex(&keccak::sha3_256(&[&ct])), "b4cfbd24cef67afd3764276c6980e0f88f8e9ca57f59b7f12fe1a9c1e72f4710");
        assert_eq!(hex(k.as_bytes()), "9cddd089ffe70e3996e76f7c8d06746df34d07e8657bc0fcf2bb0e1c3084aea1");
        assert_eq!(dk.decapsulate(&ct).unwrap().as_bytes(), k.as_bytes());
    }

    #[test]
    fn ida_y_vuelta() {
        let label = "ida y vuelta";
        println!("semilla: SHAKE256(\"{label}\" || i), i de 0 a 99");
        for i in 0..100 {
            let (dk, ek) = DecapsKey::from_seed(&bytes(label, i));
            let (ct, k) = encapsulate_with(&ek, &bytes("mensaje", i)).unwrap();
            assert_eq!(dk.decapsulate(&ct).unwrap().as_bytes(), k.as_bytes(), "i = {i}");
            let again = DecapsKey::from_bytes(dk.as_bytes()).unwrap();
            assert_eq!(again.decapsulate(&ct).unwrap().as_bytes(), k.as_bytes(), "i = {i}");
        }
        // Con el azar del sistema: claves y secretos distintos cada vez.
        let (dk, ek) = generate().unwrap();
        let (ct, k) = encapsulate(&ek).unwrap();
        let (ct2, k2) = encapsulate(&ek).unwrap();
        assert_eq!(dk.decapsulate(&ct).unwrap().as_bytes(), k.as_bytes());
        assert_eq!(dk.decapsulate(&ct2).unwrap().as_bytes(), k2.as_bytes());
        assert_ne!(ct, ct2);
        assert_ne!(k.as_bytes(), k2.as_bytes());
        assert_ne!(generate().unwrap().1, ek);
    }

    /// Un cifrado o una clave alterados no dan error: sale `J(z || c)` (FIPS 203, algoritmo 18).
    #[test]
    fn rechazo_implicito() {
        let seed: [u8; 64] = bytes("rechazo", 0);
        let (dk, ek) = DecapsKey::from_seed(&seed);
        let (ct, k) = encapsulate_with(&ek, &[5; 32]).unwrap();
        for i in (0..CT_LEN).step_by(37).chain([CT_LEN - 1]) {
            let mut bad = ct;
            bad[i] ^= 1 << (i % 8);
            let got = dk.decapsulate(&bad).unwrap();
            let mut want = [0u8; SS_LEN];
            keccak::shake256(&[&seed[32..], &bad], &mut want);
            assert_eq!(got.as_bytes(), &want, "byte {i}");
            assert_ne!(got.as_bytes(), k.as_bytes());
        }
        // Privada alterada (el resumen de la publica sigue bien): otro secreto, sin error.
        let mut other = *dk.as_bytes();
        other[0] ^= 1;
        let got = DecapsKey::from_bytes(&other).unwrap().decapsulate(&ct).unwrap();
        assert_ne!(got.as_bytes(), k.as_bytes());
    }

    #[test]
    fn entradas_rechazadas() {
        let (dk, ek) = DecapsKey::from_seed(&bytes("entradas", 0));
        let m = [1u8; 32];
        for bad in [&ek[..EK_LEN - 1], &[&ek[..], &[0]].concat(), &[]] {
            assert!(encapsulate_with(bad, &m).is_err());
            assert!(encapsulate(bad).is_err());
        }
        // Coeficiente igual a q o mayor, en el primer y en el ultimo hueco de 12 bits; q - 1 vale.
        let t = ek[..DK_PKE_LEN].len() / 3;
        for (value, ok) in [(Q - 1, true), (Q, false), (4095, false)] {
            for pos in [0, 1, 2 * t - 2, 2 * t - 1] {
                let mut bad = ek;
                let c = &mut bad[pos / 2 * 3..pos / 2 * 3 + 3];
                if pos % 2 == 0 {
                    c[0] = value as u8;
                    c[1] = (c[1] & 0xf0) | (value >> 8) as u8;
                } else {
                    c[1] = (c[1] & 0x0f) | ((value & 15) << 4) as u8;
                    c[2] = (value >> 4) as u8;
                }
                assert_eq!(encapsulate_with(&bad, &m).is_ok(), ok, "{value} en {pos}");
            }
        }
        let (ct, _) = encapsulate_with(&ek, &m).unwrap();
        for bad in [&ct[..CT_LEN - 1], &[&ct[..], &[0]].concat(), &[]] {
            assert!(dk.decapsulate(bad).is_err());
        }
        let raw = dk.as_bytes();
        assert!(DecapsKey::from_bytes(&raw[..DK_LEN - 1]).is_err());
        assert!(DecapsKey::from_bytes(&[&raw[..], &[0]].concat()).is_err());
        // Ni la publica de dentro ni su resumen se pueden cambiar.
        for at in [DK_PKE_LEN, DK_PKE_LEN + EK_LEN - 1, DK_PKE_LEN + EK_LEN, DK_PKE_LEN + EK_LEN + 31] {
            let mut bad = *raw;
            bad[at] ^= 1;
            assert!(DecapsKey::from_bytes(&bad).is_err(), "{at}");
        }
    }
}
