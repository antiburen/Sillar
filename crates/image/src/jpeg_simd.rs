//! La IDCT de 8x8 de `jpeg.rs` con AVX2 (las ocho columnas, y luego las ocho filas, a la vez) y con
//! SSE4.1 (de cuatro en cuatro). Las dos dan exactamente lo mismo que `jpeg::idct8_scalar`, que es la
//! referencia y el camino en una CPU sin ellas. La cuenta es la misma (`transform!`).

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
/// `idct_1d` de varias columnas (o filas) a la vez, una por carril: el elemento `i` de `$s` lleva
/// la entrada `i` de cada una. Las operaciones las pone cada ancho de registro.
macro_rules! transform {
    ($s:expr, $add:ident, $sub:ident, $mul:ident, $set1:ident, $shl:ident) => {{
        let s = $s;
        let p1 = $mul($add(s[2], s[6]), $set1(const { f2f(0.541_196_1) }));
        let t2 = $add(p1, $mul(s[6], $set1(const { f2f(-1.847_759) })));
        let t3 = $add(p1, $mul(s[2], $set1(const { f2f(0.765_366_9) })));
        let t0 = $shl::<12>($add(s[0], s[4]));
        let t1 = $shl::<12>($sub(s[0], s[4]));
        let x = [$add(t0, t3), $add(t1, t2), $sub(t1, t2), $sub(t0, t3)];
        let (t0, t1, t2, t3) = (s[7], s[5], s[3], s[1]);
        let p3 = $add(t0, t2);
        let p4 = $add(t1, t3);
        let p1 = $add(t0, t3);
        let p2 = $add(t1, t2);
        let p5 = $mul($add(p3, p4), $set1(const { f2f(1.175_875_6) }));
        let t0 = $mul(t0, $set1(const { f2f(0.298_631_34) }));
        let t1 = $mul(t1, $set1(const { f2f(2.053_12) }));
        let t2 = $mul(t2, $set1(const { f2f(3.072_711) }));
        let t3 = $mul(t3, $set1(const { f2f(1.501_321_1) }));
        let p1 = $add(p5, $mul(p1, $set1(const { f2f(-0.899_976_2) })));
        let p2 = $add(p5, $mul(p2, $set1(const { f2f(-2.562_915_4) })));
        let p3 = $mul(p3, $set1(const { f2f(-1.961_570_6) }));
        let p4 = $mul(p4, $set1(const { f2f(-0.390_180_64) }));
        let t = [$add($add(t3, p1), p4), $add($add(t2, p2), p3), $add($add(t1, p2), p4), $add($add(t0, p1), p3)];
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
        let (x, t) = transform!(s, _mm256_add_epi32, _mm256_sub_epi32, _mm256_mullo_epi32, _mm256_set1_epi32, _mm256_slli_epi32);
        let mut v = [zero; 8];
        for k in 0..4 {
            let x = add!(x[k], _mm256_set1_epi32(512));
            v[k] = _mm256_blendv_epi8(_mm256_srai_epi32::<10>(add!(x, t[k])), dc, flat);
            v[7 - k] = _mm256_blendv_epi8(_mm256_srai_epi32::<10>(sub!(x, t[k])), dc, flat);
        }
        let (x, t) = transform!(transpose!(v), _mm256_add_epi32, _mm256_sub_epi32, _mm256_mullo_epi32, _mm256_set1_epi32, _mm256_slli_epi32);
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

// ---------------------------------------------------------------- SSE4.1

macro_rules! transform4 {
    ($s:expr) => {
        transform!($s, _mm_add_epi32, _mm_sub_epi32, _mm_mullo_epi32, _mm_set1_epi32, _mm_slli_epi32)
    };
}

/// Traspone cuatro vectores de cuatro enteros.
macro_rules! transpose4 {
    ($r:expr) => {{
        let [r0, r1, r2, r3] = $r;
        let (a, b) = (_mm_unpacklo_epi32(r0, r1), _mm_unpackhi_epi32(r0, r1));
        let (c, d) = (_mm_unpacklo_epi32(r2, r3), _mm_unpackhi_epi32(r2, r3));
        [_mm_unpacklo_epi64(a, c), _mm_unpackhi_epi64(a, c), _mm_unpacklo_epi64(b, d), _mm_unpackhi_epi64(b, d)]
    }};
}

/// La pasada por columnas de cuatro de ellas. Las columnas sin AC se rellenan con su DC, como en la
/// escalar.
macro_rules! columns4 {
    ($s:expr) => {{
        let s: [__m128i; 8] = $s;
        let zero = _mm_setzero_si128();
        let mut ac = s[1];
        for r in 2..8 {
            ac = _mm_or_si128(ac, s[r]);
        }
        let flat = _mm_cmpeq_epi32(ac, zero);
        let dc = _mm_slli_epi32::<2>(s[0]);
        let (x, t) = transform4!(s);
        let mut v = [zero; 8];
        for k in 0..4 {
            let x = _mm_add_epi32(x[k], _mm_set1_epi32(512));
            v[k] = _mm_blendv_epi8(_mm_srai_epi32::<10>(_mm_add_epi32(x, t[k])), dc, flat);
            v[7 - k] = _mm_blendv_epi8(_mm_srai_epi32::<10>(_mm_sub_epi32(x, t[k])), dc, flat);
        }
        v
    }};
}

/// La pasada por filas de cuatro de ellas: `o[k]` es la columna `k` de la salida.
macro_rules! rows4 {
    ($s:expr) => {{
        let (x, t) = transform4!($s);
        let mut o = [_mm_setzero_si128(); 8];
        for k in 0..4 {
            let x = _mm_add_epi32(x[k], _mm_set1_epi32(65536 + (128 << 17)));
            o[k] = _mm_srai_epi32::<17>(_mm_add_epi32(x, t[k]));
            o[7 - k] = _mm_srai_epi32::<17>(_mm_sub_epi32(x, t[k]));
        }
        o
    }};
}

sillar_arch::simd_fn! {
    /// `idct8_scalar` de cuatro en cuatro. Los coeficientes que son cero en toda la mitad de abajo,
    /// o en toda la de la derecha, se quedan como constantes y su cuenta desaparece al compilar.
    pub(crate) fn idct8_sse(Sse41; b: &[i16; 64], q: &[u16; 64], out: &mut [u8; 64]) {
        let zero = _mm_setzero_si128();
        // `left[r]` y `right[r]`: la fila `r`, columnas 0 a 3 y 4 a 7.
        let (mut left, mut right) = ([zero; 8], [zero; 8]);
        let (mut low, mut east) = (zero, zero);
        for r in 0..8 {
            let (Some(b), Some(q)) = (chunk::<i16, 8>(b, r * 8), chunk::<u16, 8>(q, r * 8)) else { return };
            let (b, q) = (simd::load128(b), simd::load128(q));
            left[r] = _mm_mullo_epi32(_mm_cvtepi16_epi32(b), _mm_cvtepu16_epi32(q));
            right[r] = _mm_mullo_epi32(_mm_cvtepi16_epi32(_mm_srli_si128::<8>(b)), _mm_cvtepu16_epi32(_mm_srli_si128::<8>(q)));
            if r >= 4 {
                low = _mm_or_si128(low, b);
            }
            east = _mm_or_si128(east, _mm_srli_si128::<8>(b));
        }
        let (flat_low, flat_east) = (_mm_testz_si128(low, low) != 0, _mm_testz_si128(east, east) != 0);
        macro_rules! top {
            ($s:expr) => {{
                let s = $s;
                [s[0], s[1], s[2], s[3], zero, zero, zero, zero]
            }};
        }
        let v = if flat_low { columns4!(top!(left)) } else { columns4!(left) };
        let w = if flat_east {
            [zero; 8]
        } else if flat_low {
            columns4!(top!(right))
        } else {
            columns4!(right)
        };
        for half in 0..2 {
            let at = half * 4;
            let a = transpose4!([v[at], v[at + 1], v[at + 2], v[at + 3]]);
            let o = if flat_east {
                rows4!([a[0], a[1], a[2], a[3], zero, zero, zero, zero])
            } else {
                let e = transpose4!([w[at], w[at + 1], w[at + 2], w[at + 3]]);
                rows4!([a[0], a[1], a[2], a[3], e[0], e[1], e[2], e[3]])
            };
            let first = transpose4!([o[0], o[1], o[2], o[3]]);
            let last = transpose4!([o[4], o[5], o[6], o[7]]);
            // Dos filas por registro, saturadas a 0..255.
            for pair in 0..2 {
                let y = pair * 2;
                let one = _mm_packs_epi32(first[y], last[y]);
                let two = _mm_packs_epi32(first[y + 1], last[y + 1]);
                if let Some(o) = chunk_mut::<u8, 16>(out, (at + y) * 8) {
                    simd::store128(o, _mm_packus_epi16(one, two));
                }
            }
        }
    }
}
