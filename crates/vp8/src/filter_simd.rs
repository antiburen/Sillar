//! El filtro de bucle (RFC 6386, seccion 15) de 16 en 16 pixeles: los de un filo de luma, o los dos de color
//! juntos (8 de U y 8 de V). Da lo mismo, byte a byte, que el escalar de `filter.rs`.

// Con indices: los adaptadores de iteradores se compilan sin la caracteristica de la CPU (ver `sillar_arch::simd`).
#![allow(clippy::needless_range_loop)]

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

#[cfg(target_arch = "x86_64")]
use sillar_arch::simd::{chunk, chunk_mut, load64, load128, store64, store128};

use crate::filter::Kind;

/// Los umbrales de un filo (seccion 15.2).
#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) thresh: i32,
    pub(crate) ilimit: i32,
    pub(crate) hev: i32,
}

// Macros y no funciones: asi todo se compila dentro de las funciones con la caracteristica.

macro_rules! splat {
    ($v:expr) => {
        _mm_set1_epi8(($v) as u8 as i8)
    };
}

macro_rules! abs_diff {
    ($a:expr, $b:expr) => {
        _mm_or_si128(_mm_subs_epu8($a, $b), _mm_subs_epu8($b, $a))
    };
}

/// `0xff` donde `a <= b`, sin signo.
macro_rules! at_most {
    ($a:expr, $b:expr) => {
        _mm_cmpeq_epi8(_mm_subs_epu8($a, $b), _mm_setzero_si128())
    };
}

/// Desplazamiento aritmetico de bytes con signo: `$shift` es 8 mas los bits.
macro_rules! shift {
    ($a:expr, $shift:literal) => {{
        let a = $a;
        _mm_packs_epi16(_mm_srai_epi16::<$shift>(_mm_unpacklo_epi8(a, a)), _mm_srai_epi16::<$shift>(_mm_unpackhi_epi8(a, a)))
    }};
}

/// Filtra las columnas de `$v` (p3, p2, p1, p0, q0, q1, q2, q3).
macro_rules! kernel {
    ($v:ident, $kind:expr, $limits:expr) => {{
        let (kind, limits): (Kind, Limits) = ($kind, $limits);
        let [p3, p2, p1, p0, q0, q1, q2, q3] = $v;
        let flat = _mm_and_si128(_mm_srli_epi16::<1>(abs_diff!(p1, q1)), splat!(0x7f));
        let edge = abs_diff!(p0, q0);
        let mut mask = at_most!(_mm_adds_epu8(_mm_adds_epu8(edge, edge), flat), splat!(limits.thresh));
        let near = _mm_max_epu8(abs_diff!(p1, p0), abs_diff!(q1, q0));
        if kind != Kind::Simple {
            let far = _mm_max_epu8(_mm_max_epu8(abs_diff!(p3, p2), abs_diff!(p2, p1)), _mm_max_epu8(abs_diff!(q3, q2), abs_diff!(q2, q1)));
            mask = _mm_and_si128(mask, at_most!(_mm_max_epu8(near, far), splat!(limits.ilimit)));
        }
        // Con signo: el valor menos 128.
        let sign = splat!(0x80);
        let (mut ps2, mut ps1, mut ps0) = (_mm_xor_si128(p2, sign), _mm_xor_si128(p1, sign), _mm_xor_si128(p0, sign));
        let (mut qs0, mut qs1, mut qs2) = (_mm_xor_si128(q0, sign), _mm_xor_si128(q1, sign), _mm_xor_si128(q2, sign));
        let outer = _mm_subs_epi8(ps1, qs1);
        let d = _mm_subs_epi8(qs0, ps0);
        // `$a + 3 * d`, saturando.
        macro_rules! plus_three {
            ($a:expr) => {
                _mm_adds_epi8(_mm_adds_epi8(_mm_adds_epi8($a, d), d), d)
            };
        }
        // Mueve p0 y q0 segun `$f` y da lo restado a q0.
        macro_rules! two {
            ($f:expr) => {{
                let f = $f;
                let f1 = shift!(_mm_adds_epi8(f, splat!(4)), 11);
                qs0 = _mm_subs_epi8(qs0, f1);
                ps0 = _mm_adds_epi8(ps0, shift!(_mm_adds_epi8(f, splat!(3)), 11));
                f1
            }};
        }
        match kind {
            Kind::Simple => {
                two!(_mm_and_si128(plus_three!(outer), mask));
            }
            Kind::Inner => {
                // Donde hay mucha diferencia junto al filo solo se mueven p0 y q0.
                let calm = at_most!(near, splat!(limits.hev));
                let f1 = two!(_mm_and_si128(plus_three!(_mm_andnot_si128(calm, outer)), mask));
                let u = _mm_and_si128(shift!(_mm_adds_epi8(f1, splat!(1)), 9), calm);
                qs1 = _mm_subs_epi8(qs1, u);
                ps1 = _mm_adds_epi8(ps1, u);
            }
            Kind::Macroblock => {
                let calm = at_most!(near, splat!(limits.hev));
                let w = _mm_and_si128(plus_three!(outer), mask);
                two!(_mm_andnot_si128(calm, w));
                let a = _mm_and_si128(w, calm);
                let lo = _mm_srai_epi16::<8>(_mm_unpacklo_epi8(a, a));
                let hi = _mm_srai_epi16::<8>(_mm_unpackhi_epi8(a, a));
                // `(k * a + 63) >> 7`.
                macro_rules! tap {
                    ($k:literal) => {{
                        let k = _mm_set1_epi16($k);
                        let round = _mm_set1_epi16(63);
                        _mm_packs_epi16(
                            _mm_srai_epi16::<7>(_mm_add_epi16(_mm_mullo_epi16(lo, k), round)),
                            _mm_srai_epi16::<7>(_mm_add_epi16(_mm_mullo_epi16(hi, k), round)),
                        )
                    }};
                }
                let (a1, a2, a3) = (tap!(27), tap!(18), tap!(9));
                qs0 = _mm_subs_epi8(qs0, a1);
                ps0 = _mm_adds_epi8(ps0, a1);
                qs1 = _mm_subs_epi8(qs1, a2);
                ps1 = _mm_adds_epi8(ps1, a2);
                qs2 = _mm_subs_epi8(qs2, a3);
                ps2 = _mm_adds_epi8(ps2, a3);
            }
        }
        $v = [
            p3,
            _mm_xor_si128(ps2, sign),
            _mm_xor_si128(ps1, sign),
            _mm_xor_si128(ps0, sign),
            _mm_xor_si128(qs0, sign),
            _mm_xor_si128(qs1, sign),
            _mm_xor_si128(qs2, sign),
            q3,
        ];
    }};
}

/// 16 filas de 8 bytes a 8 columnas de 16.
macro_rules! columns {
    ($r:expr) => {{
        let r: [__m128i; 16] = $r;
        let zero = _mm_setzero_si128();
        let mut a = [zero; 8];
        for i in 0..8 {
            a[i] = _mm_unpacklo_epi8(r[2 * i], r[2 * i + 1]);
        }
        let mut b = [zero; 8];
        for i in 0..4 {
            b[2 * i] = _mm_unpacklo_epi16(a[2 * i], a[2 * i + 1]);
            b[2 * i + 1] = _mm_unpackhi_epi16(a[2 * i], a[2 * i + 1]);
        }
        let mut c = [zero; 8];
        for half in 0..2 {
            let at = 4 * half;
            c[at] = _mm_unpacklo_epi32(b[at], b[at + 2]);
            c[at + 1] = _mm_unpackhi_epi32(b[at], b[at + 2]);
            c[at + 2] = _mm_unpacklo_epi32(b[at + 1], b[at + 3]);
            c[at + 3] = _mm_unpackhi_epi32(b[at + 1], b[at + 3]);
        }
        let mut out = [zero; 8];
        for i in 0..4 {
            out[2 * i] = _mm_unpacklo_epi64(c[i], c[4 + i]);
            out[2 * i + 1] = _mm_unpackhi_epi64(c[i], c[4 + i]);
        }
        out
    }};
}

/// Lo contrario de `columns!`: cada registro lleva dos filas de 8.
macro_rules! rows {
    ($c:expr) => {{
        let c: [__m128i; 8] = $c;
        let mut out = [_mm_setzero_si128(); 8];
        macro_rules! half {
            ($unpack:ident, $at:expr) => {{
                let (a, b) = ($unpack(c[0], c[1]), $unpack(c[2], c[3]));
                let (d, e) = ($unpack(c[4], c[5]), $unpack(c[6], c[7]));
                let (i, j) = (_mm_unpacklo_epi16(a, b), _mm_unpackhi_epi16(a, b));
                let (k, l) = (_mm_unpacklo_epi16(d, e), _mm_unpackhi_epi16(d, e));
                out[$at] = _mm_unpacklo_epi32(i, k);
                out[$at + 1] = _mm_unpackhi_epi32(i, k);
                out[$at + 2] = _mm_unpacklo_epi32(j, l);
                out[$at + 3] = _mm_unpackhi_epi32(j, l);
            }};
        }
        half!(_mm_unpacklo_epi8, 0);
        half!(_mm_unpackhi_epi8, 4);
        out
    }};
}

sillar_arch::simd_fn! {
    /// Un filo horizontal de luma: `at` es el primer pixel de debajo.
    pub(crate) fn luma_across_rows(Ssse3; p: &mut [u8], stride: usize, at: usize, kind: Kind, limits: Limits) {
        let first = at - 4 * stride;
        let mut v = [_mm_setzero_si128(); 8];
        for k in 0..8 {
            let Some(row) = chunk::<u8, 16>(p, first + k * stride) else { return };
            v[k] = load128(row);
        }
        kernel!(v, kind, limits);
        for k in 1..7 {
            let Some(row) = chunk_mut::<u8, 16>(p, first + k * stride) else { return };
            store128(row, v[k]);
        }
    }
}

sillar_arch::simd_fn! {
    /// El mismo filo horizontal en U y en V.
    pub(crate) fn chroma_across_rows(Ssse3; u: &mut [u8], v_plane: &mut [u8], stride: usize, at: usize, kind: Kind, limits: Limits) {
        let first = at - 4 * stride;
        let mut v = [_mm_setzero_si128(); 8];
        for k in 0..8 {
            let (Some(a), Some(b)) = (chunk::<u8, 8>(u, first + k * stride), chunk::<u8, 8>(v_plane, first + k * stride)) else { return };
            v[k] = _mm_unpacklo_epi64(load64(a), load64(b));
        }
        kernel!(v, kind, limits);
        for k in 1..7 {
            let (Some(a), Some(b)) = (chunk_mut::<u8, 8>(u, first + k * stride), chunk_mut::<u8, 8>(v_plane, first + k * stride)) else { return };
            store64(a, v[k]);
            store64(b, _mm_srli_si128::<8>(v[k]));
        }
    }
}

sillar_arch::simd_fn! {
    /// Un filo vertical de luma: `at` es el pixel de arriba a la derecha del filo.
    pub(crate) fn luma_across_columns(Ssse3; p: &mut [u8], stride: usize, at: usize, kind: Kind, limits: Limits) {
        let first = at - 4;
        let mut r = [_mm_setzero_si128(); 16];
        for k in 0..16 {
            let Some(row) = chunk::<u8, 8>(p, first + k * stride) else { return };
            r[k] = load64(row);
        }
        let mut v = columns!(r);
        kernel!(v, kind, limits);
        let pairs = rows!(v);
        for k in 0..8 {
            let Some(row) = chunk_mut::<u8, 8>(p, first + 2 * k * stride) else { return };
            store64(row, pairs[k]);
            let Some(row) = chunk_mut::<u8, 8>(p, first + (2 * k + 1) * stride) else { return };
            store64(row, _mm_srli_si128::<8>(pairs[k]));
        }
    }
}

sillar_arch::simd_fn! {
    /// El mismo filo vertical en U y en V.
    pub(crate) fn chroma_across_columns(Ssse3; u: &mut [u8], v_plane: &mut [u8], stride: usize, at: usize, kind: Kind, limits: Limits) {
        let first = at - 4;
        let mut r = [_mm_setzero_si128(); 16];
        for k in 0..8 {
            let (Some(a), Some(b)) = (chunk::<u8, 8>(u, first + k * stride), chunk::<u8, 8>(v_plane, first + k * stride)) else { return };
            r[k] = load64(a);
            r[8 + k] = load64(b);
        }
        let mut v = columns!(r);
        kernel!(v, kind, limits);
        let pairs = rows!(v);
        for k in 0..8 {
            let plane = if k < 4 { &mut *u } else { &mut *v_plane };
            let top = first + 2 * (k % 4) * stride;
            let Some(row) = chunk_mut::<u8, 8>(plane, top) else { return };
            store64(row, pairs[k]);
            let Some(row) = chunk_mut::<u8, 8>(plane, top + stride) else { return };
            store64(row, _mm_srli_si128::<8>(pairs[k]));
        }
    }
}
