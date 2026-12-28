//! La IDCT de 8x8 de `jpeg.rs` con AVX2: las ocho columnas, y luego las ocho filas, a la vez. Da
//! exactamente lo mismo que `jpeg::idct8_scalar`, que es la referencia y el camino en una CPU sin
//! AVX2.

#[cfg(target_arch = "x86_64")]
use crate::jpeg::f2f;
#[cfg(target_arch = "x86_64")]
use sillar_arch::simd::{self, chunk, chunk_mut};
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

// Macros y no funciones: las intrinsecas solo son seguras dentro de las funciones de `simd_fn!`.

macro_rules! add {
    ($a:expr, $b:expr) => {
        _mm256_add_epi32($a, $b)
    };
}
macro_rules! sub {
    ($a:expr, $b:expr) => {
        _mm256_sub_epi32($a, $b)
    };
}
macro_rules! scale {
    ($a:expr, $k:literal) => {
        _mm256_mullo_epi32($a, _mm256_set1_epi32(const { f2f($k) }))
    };
}

/// `idct_1d` de ocho en ocho: el elemento `i` de `$s` lleva en cada carril la entrada `i` de una
/// columna (o de una fila).
macro_rules! transform {
    ($s:expr) => {{
        let s: [__m256i; 8] = $s;
        let p1 = scale!(add!(s[2], s[6]), 0.541_196_1);
        let t2 = add!(p1, scale!(s[6], -1.847_759));
        let t3 = add!(p1, scale!(s[2], 0.765_366_9));
        let t0 = _mm256_slli_epi32::<12>(add!(s[0], s[4]));
        let t1 = _mm256_slli_epi32::<12>(sub!(s[0], s[4]));
        let x = [add!(t0, t3), add!(t1, t2), sub!(t1, t2), sub!(t0, t3)];
        let (t0, t1, t2, t3) = (s[7], s[5], s[3], s[1]);
        let p3 = add!(t0, t2);
        let p4 = add!(t1, t3);
        let p1 = add!(t0, t3);
        let p2 = add!(t1, t2);
        let p5 = scale!(add!(p3, p4), 1.175_875_6);
        let t0 = scale!(t0, 0.298_631_34);
        let t1 = scale!(t1, 2.053_12);
        let t2 = scale!(t2, 3.072_711);
        let t3 = scale!(t3, 1.501_321_1);
        let p1 = add!(p5, scale!(p1, -0.899_976_2));
        let p2 = add!(p5, scale!(p2, -2.562_915_4));
        let p3 = scale!(p3, -1.961_570_6);
        let p4 = scale!(p4, -0.390_180_64);
        let t = [add!(add!(t3, p1), p4), add!(add!(t2, p2), p3), add!(add!(t1, p2), p4), add!(add!(t0, p1), p3)];
        (x, t)
    }};
}

/// Traspone ocho vectores de ocho enteros.
macro_rules! transpose {
    ($r:expr) => {{
        let r: [__m256i; 8] = $r;
        let a = _mm256_unpacklo_epi32(r[0], r[1]);
        let b = _mm256_unpackhi_epi32(r[0], r[1]);
        let c = _mm256_unpacklo_epi32(r[2], r[3]);
        let d = _mm256_unpackhi_epi32(r[2], r[3]);
        let e = _mm256_unpacklo_epi32(r[4], r[5]);
        let f = _mm256_unpackhi_epi32(r[4], r[5]);
        let g = _mm256_unpacklo_epi32(r[6], r[7]);
        let h = _mm256_unpackhi_epi32(r[6], r[7]);
        let q = [
            _mm256_unpacklo_epi64(a, c),
            _mm256_unpackhi_epi64(a, c),
            _mm256_unpacklo_epi64(b, d),
            _mm256_unpackhi_epi64(b, d),
            _mm256_unpacklo_epi64(e, g),
            _mm256_unpackhi_epi64(e, g),
            _mm256_unpacklo_epi64(f, h),
            _mm256_unpackhi_epi64(f, h),
        ];
        [
            _mm256_permute2x128_si256::<0x20>(q[0], q[4]),
            _mm256_permute2x128_si256::<0x20>(q[1], q[5]),
            _mm256_permute2x128_si256::<0x20>(q[2], q[6]),
            _mm256_permute2x128_si256::<0x20>(q[3], q[7]),
            _mm256_permute2x128_si256::<0x31>(q[0], q[4]),
            _mm256_permute2x128_si256::<0x31>(q[1], q[5]),
            _mm256_permute2x128_si256::<0x31>(q[2], q[6]),
            _mm256_permute2x128_si256::<0x31>(q[3], q[7]),
        ]
    }};
}

sillar_arch::simd_fn! {
    /// `idct8_scalar` de ocho en ocho.
    pub(crate) fn idct8(Avx2; b: &[i16], q: &[u16; 64], out: &mut [u8; 64]) {
        let zero = _mm256_setzero_si256();
        let mut s = [zero; 8];
        for r in 0..8 {
            let (Some(b), Some(q)) = (chunk::<i16, 8>(b, r * 8), chunk::<u16, 8>(q, r * 8)) else { return };
            s[r] = _mm256_mullo_epi32(_mm256_cvtepi16_epi32(simd::load128(b)), _mm256_cvtepu16_epi32(simd::load128(q)));
        }
        // Las columnas sin AC se rellenan con su DC, como en la escalar.
        let mut ac = s[1];
        for r in 2..8 {
            ac = _mm256_or_si256(ac, s[r]);
        }
        let flat = _mm256_cmpeq_epi32(ac, zero);
        let dc = _mm256_slli_epi32::<2>(s[0]);
        let (x, t) = transform!(s);
        let mut v = [zero; 8];
        for k in 0..4 {
            let x = add!(x[k], _mm256_set1_epi32(512));
            v[k] = _mm256_blendv_epi8(_mm256_srai_epi32::<10>(add!(x, t[k])), dc, flat);
            v[7 - k] = _mm256_blendv_epi8(_mm256_srai_epi32::<10>(sub!(x, t[k])), dc, flat);
        }
        let (x, t) = transform!(transpose!(v));
        let mut o = [zero; 8];
        for k in 0..4 {
            let x = add!(x[k], _mm256_set1_epi32(65536 + (128 << 17)));
            o[k] = _mm256_srai_epi32::<17>(add!(x, t[k]));
            o[7 - k] = _mm256_srai_epi32::<17>(sub!(x, t[k]));
        }
        let rows = transpose!(o);
        // Las dos mitades: cuatro filas de ocho bytes, saturados a 0..255.
        let order = _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7);
        for half in 0..2 {
            let r = half * 4;
            let ab = _mm256_packs_epi32(rows[r], rows[r + 1]);
            let cd = _mm256_packs_epi32(rows[r + 2], rows[r + 3]);
            let bytes = _mm256_permutevar8x32_epi32(_mm256_packus_epi16(ab, cd), order);
            if let Some(o) = chunk_mut::<u8, 32>(out, half * 32) {
                simd::store256(o, bytes);
            }
        }
    }
}
