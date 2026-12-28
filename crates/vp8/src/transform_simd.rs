//! La transformada inversa de 4x4 (RFC 6386, seccion 14.3) sumada a la prediccion, con SSE: los mismos bytes
//! que la escalar de `transform.rs`.

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

#[cfg(target_arch = "x86_64")]
use sillar_arch::simd::{chunk, chunk_mut, load64};

/// `(x * k) >> 16` en cuatro carriles de 32 bits que llevan valores de 16.
macro_rules! scaled {
    ($x:expr, $k:expr) => {
        _mm_srai_epi32::<16>(_mm_madd_epi16($x, _mm_set1_epi32(($k) as u16 as i32)))
    };
}

/// Una pasada de la transformada sobre cuatro columnas (un registro por fila).
macro_rules! butterfly {
    ($r:expr) => {{
        let [r0, r1, r2, r3] = $r;
        // 35468 no cabe en 16 bits con signo: se multiplica por lo que le falta a 65536 y se suma `x`.
        let sine = |x: __m128i| _mm_add_epi32(scaled!(x, 35468 - 65536), x);
        let cosine = |x: __m128i| _mm_add_epi32(x, scaled!(x, 20091));
        let (a, b) = (_mm_add_epi32(r0, r2), _mm_sub_epi32(r0, r2));
        let c = _mm_sub_epi32(sine(r1), cosine(r3));
        let d = _mm_add_epi32(cosine(r1), sine(r3));
        [_mm_add_epi32(a, d), _mm_add_epi32(b, c), _mm_sub_epi32(b, c), _mm_sub_epi32(a, d)]
    }};
}

macro_rules! transpose {
    ($r:expr) => {{
        let [r0, r1, r2, r3] = $r;
        let (a, b) = (_mm_unpacklo_epi32(r0, r1), _mm_unpackhi_epi32(r0, r1));
        let (c, d) = (_mm_unpacklo_epi32(r2, r3), _mm_unpackhi_epi32(r2, r3));
        [_mm_unpacklo_epi64(a, c), _mm_unpackhi_epi64(a, c), _mm_unpacklo_epi64(b, d), _mm_unpackhi_epi64(b, d)]
    }};
}

sillar_arch::simd_fn! {
    /// Suma en `dst[base..]` la transformada de `c`.
    pub(crate) fn idct_add(Ssse3; c: &[i16; 16], dst: &mut [u8], stride: usize, base: usize) {
        let zero = _mm_setzero_si128();
        let row = |at: usize| {
            let Some(four) = chunk::<i16, 4>(c, at) else { return zero };
            let v = load64(four);
            _mm_srai_epi32::<16>(_mm_unpacklo_epi16(v, v))
        };
        // La primera pasada deja enteros de 16 bits, como la referencia.
        let truncate = |x: __m128i| _mm_srai_epi32::<16>(_mm_slli_epi32::<16>(x));
        let [a, b, cc, d] = butterfly!([row(0), row(4), row(8), row(12)]);
        let columns = transpose!([truncate(a), truncate(b), truncate(cc), truncate(d)]);
        let round = |x: __m128i| _mm_srai_epi32::<3>(_mm_add_epi32(x, _mm_set1_epi32(4)));
        let [o0, o1, o2, o3] = butterfly!(columns);
        let rows = transpose!([round(o0), round(o1), round(o2), round(o3)]);
        for half in 0..2 {
            let (top, bottom) = (base + 2 * half * stride, base + (2 * half + 1) * stride);
            let (Some(&a), Some(&b)) = (chunk::<u8, 4>(dst, top), chunk::<u8, 4>(dst, bottom)) else { return };
            let pixels = _mm_unpacklo_epi32(_mm_cvtsi32_si128(i32::from_le_bytes(a)), _mm_cvtsi32_si128(i32::from_le_bytes(b)));
            let sum = _mm_adds_epi16(_mm_unpacklo_epi8(pixels, zero), _mm_packs_epi32(rows[2 * half], rows[2 * half + 1]));
            let out = _mm_packus_epi16(sum, sum);
            if let Some(to) = chunk_mut::<u8, 4>(dst, top) {
                *to = _mm_cvtsi128_si32(out).to_le_bytes();
            }
            if let Some(to) = chunk_mut::<u8, 4>(dst, bottom) {
                *to = _mm_cvtsi128_si32(_mm_srli_si128::<4>(out)).to_le_bytes();
            }
        }
    }
}

sillar_arch::simd_fn! {
    /// Suma `dc` a los 4x4 pixeles de `dst[base..]`, recortando.
    pub(crate) fn dc_add(Ssse3; dc: i32, dst: &mut [u8], stride: usize, base: usize) {
        // Con 255 de mas o de menos ya se recorta todo.
        let up = _mm_set1_epi8(dc.clamp(0, 255) as u8 as i8);
        let down = _mm_set1_epi8((-dc).clamp(0, 255) as u8 as i8);
        for r in 0..4 {
            let Some(row) = chunk_mut::<u8, 4>(dst, base + r * stride) else { return };
            let v = _mm_cvtsi32_si128(i32::from_le_bytes(*row));
            *row = _mm_cvtsi128_si32(_mm_subs_epu8(_mm_adds_epu8(v, up), down)).to_le_bytes();
        }
    }
}
