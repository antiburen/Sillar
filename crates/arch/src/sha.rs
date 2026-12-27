//! Compresion de SHA-1 y SHA-256 (FIPS 180-4) con las extensiones SHA. Las instrucciones tardan lo mismo con
//! cualquier dato y las ramas solo dependen del numero de bloques y de ronda.
//!
//! Cada algoritmo es una macro que recibe los nombres de sus instrucciones: el producto la expande con las
//! intrinsecas, y las pruebas, ademas, con una version en Rust de cada instruccion, para que el reparto de palabras y
//! rondas se compruebe tambien en una CPU sin ellas.

use crate::simd::{load128, store128};
use core::arch::x86_64::*;

/// `$rondas2(cdgh, abef, wk)` hace dos rondas y da el `abef` nuevo (el anterior pasa a ser `cdgh`); `$msg1` y `$msg2`
/// calculan las cuatro palabras siguientes del mensaje.
macro_rules! sha256 {
    ($estado:ident, $bloques:ident, $k:ident, $rondas2:ident, $msg1:ident, $msg2:ident) => {{
        // Cada palabra del mensaje es big-endian.
        let orden = _mm_setr_epi8(3, 2, 1, 0, 7, 6, 5, 4, 11, 10, 9, 8, 15, 14, 13, 12);
        let [a, b, c, d, e, f, g, h] = *$estado;
        // De la palabra baja a la alta, como las esperan las instrucciones.
        let mut abef = load128(&[f, e, b, a]);
        let mut cdgh = load128(&[h, g, d, c]);
        let (k, _) = $k.as_chunks::<4>();
        for bloque in $bloques {
            let (abef0, cdgh0) = (abef, cdgh);
            let (p, _) = bloque.as_chunks::<16>();
            let mut w = [_mm_setzero_si128(); 4];
            for i in 0..4 {
                w[i] = _mm_shuffle_epi8(load128(&p[i]), orden);
            }
            // Dieciseis grupos de cuatro rondas.
            for i in 0..16 {
                let j = i % 4;
                if i >= 4 {
                    // W[t] = W[t-16] + s0(W[t-15]) + W[t-7] + s1(W[t-2]).
                    let x = _mm_add_epi32($msg1(w[j], w[(j + 1) % 4]), _mm_alignr_epi8::<4>(w[(j + 3) % 4], w[(j + 2) % 4]));
                    w[j] = $msg2(x, w[(j + 3) % 4]);
                }
                let wk = _mm_add_epi32(w[j], load128(&k[i]));
                cdgh = $rondas2(cdgh, abef, wk);
                abef = $rondas2(abef, cdgh, _mm_shuffle_epi32::<0x0e>(wk));
            }
            abef = _mm_add_epi32(abef, abef0);
            cdgh = _mm_add_epi32(cdgh, cdgh0);
        }
        let (mut x, mut y) = ([0u32; 4], [0u32; 4]);
        store128(&mut x, abef);
        store128(&mut y, cdgh);
        *$estado = [x[3], x[2], y[3], y[2], x[1], x[0], y[1], y[0]];
    }};
}

/// `$rondas4::<F>(abcd, we)` hace cuatro rondas con la funcion `F`; `$nexte(abcd, w)` suma a `w` la `E` que sale del
/// `abcd` de cuatro rondas antes; `$msg1` y `$msg2` calculan las palabras siguientes.
macro_rules! sha1 {
    ($estado:ident, $bloques:ident, $rondas4:ident, $nexte:ident, $msg1:ident, $msg2:ident) => {{
        // Aqui la primera palabra va en la parte alta del registro: los 16 bytes al reves.
        let orden = _mm_setr_epi8(15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0);
        let [a, b, c, d, e] = *$estado;
        let mut abcd = load128(&[d, c, b, a]);
        let mut e = load128(&[0, 0, 0, e]);
        for bloque in $bloques {
            let abcd0 = abcd;
            let (p, _) = bloque.as_chunks::<16>();
            let mut w = [_mm_setzero_si128(); 4];
            for i in 0..4 {
                w[i] = _mm_shuffle_epi8(load128(&p[i]), orden);
            }
            // El estado de antes del ultimo grupo de rondas, de donde sale la `E` del siguiente.
            let mut antes = abcd;
            abcd = $rondas4::<0>(abcd, _mm_add_epi32(e, w[0]));
            // Los otros diecinueve grupos; la funcion (y su constante) cambia cada cinco y va en la instruccion.
            macro_rules! grupos {
                ($f:literal, $desde:literal, $hasta:literal) => {
                    for i in $desde..$hasta {
                        let j = i % 4;
                        if i >= 4 {
                            let x = _mm_xor_si128($msg1(w[j], w[(j + 1) % 4]), w[(j + 2) % 4]);
                            w[j] = $msg2(x, w[(j + 3) % 4]);
                        }
                        let we = $nexte(antes, w[j]);
                        antes = abcd;
                        abcd = $rondas4::<$f>(abcd, we);
                    }
                };
            }
            grupos!(0, 1, 5);
            grupos!(1, 5, 10);
            grupos!(2, 10, 15);
            grupos!(3, 15, 20);
            e = $nexte(antes, e);
            abcd = _mm_add_epi32(abcd, abcd0);
        }
        let (mut x, mut y) = ([0u32; 4], [0u32; 4]);
        store128(&mut x, abcd);
        store128(&mut y, e);
        *$estado = [x[3], x[2], x[1], x[0], y[3]];
    }};
}

crate::simd_fn! {
    /// Anade los bloques al estado `a..h` de SHA-256. `k` son las 64 constantes de ronda (FIPS 180-4, 4.2.2).
    pub fn sha256(ShaNi; estado: &mut [u32; 8], bloques: &[[u8; 64]], k: &[u32; 64]) {
        sha256!(estado, bloques, k, _mm_sha256rnds2_epu32, _mm_sha256msg1_epu32, _mm_sha256msg2_epu32);
    }
}

crate::simd_fn! {
    /// Anade los bloques al estado `a..e` de SHA-1.
    pub fn sha1(ShaNi; estado: &mut [u32; 5], bloques: &[[u8; 64]]) {
        sha1!(estado, bloques, _mm_sha1rnds4_epu32, _mm_sha1nexte_epu32, _mm_sha1msg1_epu32, _mm_sha1msg2_epu32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simd::{ShaNi, Sse41};

    fn palabras(v: __m128i) -> [u32; 4] {
        let mut x = [0u32; 4];
        // `store128` pide SSE2, que es parte de la base de x86_64.
        guardar(crate::simd::Ssse3::detect().unwrap(), &mut x, v);
        x
    }

    fn registro(x: [u32; 4]) -> __m128i {
        cargar(crate::simd::Ssse3::detect().unwrap(), &x)
    }

    crate::simd_fn! {
        fn guardar(Ssse3; x: &mut [u32; 4], v: __m128i) {
            store128(x, v);
        }
    }

    crate::simd_fn! {
        fn cargar(Ssse3; x: &[u32; 4]) -> __m128i {
            load128(x)
        }
    }

    // Cada instruccion, como la define el manual de la CPU. Los arreglos van de la palabra baja a la alta.

    fn rnds2(cdgh: __m128i, abef: __m128i, wk: __m128i) -> __m128i {
        let ([h, g, d, c], [f, e, b, a], k) = (palabras(cdgh), palabras(abef), palabras(wk));
        let mut s = [a, b, c, d, e, f, g, h];
        for wk in &k[..2] {
            ronda256(&mut s, *wk);
        }
        registro([s[5], s[4], s[1], s[0]])
    }

    fn sigma0(x: u32) -> u32 {
        x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3)
    }

    fn sigma1(x: u32) -> u32 {
        x.rotate_right(17) ^ x.rotate_right(19) ^ (x >> 10)
    }

    fn msg1(a: __m128i, b: __m128i) -> __m128i {
        let (w, s) = (palabras(a), palabras(b));
        let n = [w[0], w[1], w[2], w[3], s[0]];
        registro(core::array::from_fn(|i| n[i].wrapping_add(sigma0(n[i + 1]))))
    }

    fn msg2(a: __m128i, b: __m128i) -> __m128i {
        let (x, m) = (palabras(a), palabras(b));
        let w16 = x[0].wrapping_add(sigma1(m[2]));
        let w17 = x[1].wrapping_add(sigma1(m[3]));
        registro([w16, w17, x[2].wrapping_add(sigma1(w16)), x[3].wrapping_add(sigma1(w17))])
    }

    /// Constantes de ronda de SHA-1 (FIPS 180-4, 4.2.1).
    const K1: [u32; 4] = [0x5a827999, 0x6ed9eba1, 0x8f1bbcdc, 0xca62c1d6];

    fn funcion1(f: usize, b: u32, c: u32, d: u32) -> u32 {
        match f {
            0 => (b & c) ^ (!b & d),
            2 => (b & c) ^ (b & d) ^ (c & d),
            _ => b ^ c ^ d,
        }
    }

    fn rnds4<const F: i32>(abcd: __m128i, we: __m128i) -> __m128i {
        let ([d, c, b, a], w) = (palabras(abcd), palabras(we));
        let (mut a, mut b, mut c, mut d, mut e) = (a, b, c, d, 0u32);
        for i in 0..4 {
            let t = funcion1(F as usize, b, c, d).wrapping_add(a.rotate_left(5)).wrapping_add(w[3 - i]).wrapping_add(e).wrapping_add(K1[F as usize]);
            (a, b, c, d, e) = (t, a, b.rotate_left(30), c, d);
        }
        registro([d, c, b, a])
    }

    fn nexte(abcd: __m128i, w: __m128i) -> __m128i {
        let (s, mut w) = (palabras(abcd), palabras(w));
        w[3] = w[3].wrapping_add(s[3].rotate_left(30));
        registro(w)
    }

    fn msg1_1(a: __m128i, b: __m128i) -> __m128i {
        let ([w3, w2, w1, w0], [_, _, w5, w4]) = (palabras(a), palabras(b));
        registro([w5 ^ w3, w4 ^ w2, w3 ^ w1, w2 ^ w0])
    }

    fn msg2_1(a: __m128i, b: __m128i) -> __m128i {
        let ([x3, x2, x1, x0], [w15, w14, w13, _]) = (palabras(a), palabras(b));
        let w16 = (x0 ^ w13).rotate_left(1);
        let w17 = (x1 ^ w14).rotate_left(1);
        let w18 = (x2 ^ w15).rotate_left(1);
        registro([(x3 ^ w16).rotate_left(1), w18, w17, w16])
    }

    crate::simd_fn! {
        fn modelo256(Sse41; estado: &mut [u32; 8], bloques: &[[u8; 64]], k: &[u32; 64]) {
            sha256!(estado, bloques, k, rnds2, msg1, msg2);
        }
    }

    crate::simd_fn! {
        fn modelo1(Sse41; estado: &mut [u32; 5], bloques: &[[u8; 64]]) {
            sha1!(estado, bloques, rnds4, nexte, msg1_1, msg2_1);
        }
    }

    // La norma ronda a ronda, como referencia.

    fn ronda256(s: &mut [u32; 8], wk: u32) {
        let [a, b, c, d, e, f, g, h] = *s;
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let t1 = h.wrapping_add(s1).wrapping_add((e & f) ^ (!e & g)).wrapping_add(wk);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
        *s = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
    }

    fn mensaje<const N: usize>(b: &[u8; 64], sigue: impl Fn(&[u32; N], usize) -> u32) -> [u32; N] {
        let mut w = [0u32; N];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
        }
        for i in 16..N {
            w[i] = sigue(&w, i);
        }
        w
    }

    fn referencia256(h: &mut [u32; 8], bloques: &[[u8; 64]], k: &[u32; 64]) {
        for b in bloques {
            let w = mensaje::<64>(b, |w, i| w[i - 16].wrapping_add(sigma0(w[i - 15])).wrapping_add(w[i - 7]).wrapping_add(sigma1(w[i - 2])));
            let mut s = *h;
            for i in 0..64 {
                ronda256(&mut s, k[i].wrapping_add(w[i]));
            }
            for i in 0..8 {
                h[i] = h[i].wrapping_add(s[i]);
            }
        }
    }

    fn referencia1(h: &mut [u32; 5], bloques: &[[u8; 64]]) {
        for bloque in bloques {
            let w = mensaje::<80>(bloque, |w, i| (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1));
            let [mut a, mut b, mut c, mut d, mut e] = *h;
            for i in 0..80 {
                let t = a.rotate_left(5).wrapping_add(funcion1(i / 20, b, c, d)).wrapping_add(e).wrapping_add(K1[i / 20]).wrapping_add(w[i]);
                (a, b, c, d, e) = (t, a, b.rotate_left(30), c, d);
            }
            for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
                *x = x.wrapping_add(y);
            }
        }
    }

    /// Bloques, estados y constantes cualesquiera: la compresion no depende de sus valores.
    fn entradas(semilla: u32) -> ([[u8; 64]; 5], [u32; 8], [u32; 64]) {
        let mut x = semilla | 1;
        let mut azar = move || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        };
        let bloques = core::array::from_fn(|_| core::array::from_fn(|_| (azar() >> 11) as u8));
        (bloques, core::array::from_fn(|_| azar()), core::array::from_fn(|_| azar()))
    }

    #[test]
    fn el_reparto_de_rondas_con_las_instrucciones_en_rust() {
        let Some(t) = Sse41::detect() else { return };
        for semilla in 0..40 {
            let (bloques, estado, k) = entradas(semilla * 7919);
            let n = semilla as usize % 6;
            let (mut a, mut b) = (estado, estado);
            modelo256(t, &mut a, &bloques[..n], &k);
            referencia256(&mut b, &bloques[..n], &k);
            assert_eq!(a, b, "SHA-256, semilla {semilla}");
            let cinco: [u32; 5] = core::array::from_fn(|i| estado[i]);
            let (mut a, mut b) = (cinco, cinco);
            modelo1(t, &mut a, &bloques[..n]);
            referencia1(&mut b, &bloques[..n]);
            assert_eq!(a, b, "SHA-1, semilla {semilla}");
        }
    }

    /// Solo hace algo en una CPU con las extensiones: las intrinsecas de verdad contra la norma.
    #[test]
    fn las_instrucciones_contra_la_norma() {
        let Some(t) = ShaNi::detect() else { return };
        for semilla in 0..200 {
            let (bloques, estado, k) = entradas(semilla * 104_729);
            let n = semilla as usize % 6;
            let (mut a, mut b) = (estado, estado);
            sha256(t, &mut a, &bloques[..n], &k);
            referencia256(&mut b, &bloques[..n], &k);
            assert_eq!(a, b, "SHA-256, semilla {semilla}");
            let cinco: [u32; 5] = core::array::from_fn(|i| estado[i]);
            let (mut a, mut b) = (cinco, cinco);
            sha1(t, &mut a, &bloques[..n]);
            referencia1(&mut b, &bloques[..n]);
            assert_eq!(a, b, "SHA-1, semilla {semilla}");
        }
    }
}
