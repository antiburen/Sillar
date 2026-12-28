//! Los filtros de subpixel (RFC 6386, seccion 18) con SSSE3, de 8 en 8 pixeles. Dan lo mismo, byte a byte,
//! que el escalar de `mc.rs`.

// Con indices: los adaptadores de iteradores se compilan sin la caracteristica de la CPU (ver `sillar_arch::simd`).
#![allow(clippy::needless_range_loop)]

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

#[cfg(target_arch = "x86_64")]
use sillar_arch::simd::{chunk, load64, load128, store64};

/// Los bytes que junta cada pareja de coeficientes: (1, 2), (3, 4) y (0, 5), para que ningun
/// producto de `pmaddubsw` sature (ningun par suma mas de 128 en positivo).
const PAIRS: [[u8; 16]; 3] = [
    [1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9],
    [3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11],
    [0, 5, 1, 6, 2, 7, 3, 8, 4, 9, 5, 10, 6, 11, 7, 12],
];

/// Los coeficientes de cada pareja, como bytes intercalados. Solo con fraccion distinta de cero (con
/// cero hay un 128 que no cabe).
#[inline(always)]
fn pair_taps(t: &[i16; 6]) -> [i16; 3] {
    let pair = |a: i16, b: i16| i16::from_le_bytes([a as u8, b as u8]);
    [pair(t[1], t[2]), pair(t[3], t[4]), pair(t[0], t[5])]
}

/// Suma los tres productos y redondea. El de fuera va primero con el menor de los otros: asi solo
/// satura lo que de todos modos se recorta a 255.
macro_rules! combine {
    ($a:expr, $b:expr, $c:expr, $k:expr) => {{
        let x = _mm_maddubs_epi16($c, _mm_set1_epi16($k[2]));
        let (a, b) = (_mm_maddubs_epi16($a, _mm_set1_epi16($k[0])), _mm_maddubs_epi16($b, _mm_set1_epi16($k[1])));
        let sum = _mm_adds_epi16(_mm_adds_epi16(x, _mm_min_epi16(a, b)), _mm_max_epi16(a, b));
        let value = _mm_srai_epi16::<7>(_mm_adds_epi16(sum, _mm_set1_epi16(64)));
        _mm_packus_epi16(value, value)
    }};
}

/// 8 pixeles filtrados a lo largo de la fila; `$src` empieza dos antes del primero.
macro_rules! across {
    ($src:expr, $k:expr) => {{
        let s = load128($src);
        combine!(_mm_shuffle_epi8(s, load128(&PAIRS[0])), _mm_shuffle_epi8(s, load128(&PAIRS[1])), _mm_shuffle_epi8(s, load128(&PAIRS[2])), $k)
    }};
}

/// Guarda los primeros `w` (8 o 4) pixeles de `v`.
#[inline(always)]
fn put(dst: &mut [u8], at: usize, w: usize, v: [u8; 8]) {
    if let Some(out) = dst.get_mut(at..at + w) {
        out.copy_from_slice(&v[..w]);
    }
}

sillar_arch::simd_fn! {
    /// El bloque de `w` (16, 8 o 4) x `h` cuyo primer pixel de origen es `src[from]`, con los filtros `tx` y `ty`;
    /// uno con 128 en el centro no hace nada.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn filter_block(Ssse3; dst: &mut [u8], to: usize, ds: usize, src: &[u8], from: usize, ss: usize, w: usize, h: usize, tx: &[i16; 6], ty: &[i16; 6]) {
        let (kx, ky) = (pair_taps(tx), pair_taps(ty));
        let step = w.min(8);
        // Sin pasada vertical la horizontal escribe el resultado; sin horizontal, la vertical lee del origen.
        let mut mid = [0u8; 16 * 21];
        if tx[2] != 128 {
            let (first, rows) = if ty[2] != 128 { (from - 2 * ss, h + 5) } else { (from, h) };
            for r in 0..rows {
                for half in 0..w.div_ceil(8) {
                    let x = 8 * half;
                    let Some(s) = chunk::<u8, 16>(src, first + r * ss + x - 2) else { return };
                    let v = across!(s, kx);
                    let mut out = [0u8; 8];
                    store64(&mut out, v);
                    if ty[2] != 128 {
                        put(&mut mid, r * 16 + x, step, out);
                    } else {
                        put(dst, to + r * ds + x, step, out);
                    }
                }
            }
        }
        if ty[2] == 128 {
            return;
        }
        let (rows_src, rows_at, stride): (&[u8], usize, usize) = if tx[2] != 128 { (&mid, 0, 16) } else { (src, from - 2 * ss, ss) };
        for r in 0..h {
            for half in 0..w.div_ceil(8) {
                let x = 8 * half;
                let at = rows_at + r * stride + x;
                let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    chunk::<u8, 8>(rows_src, at),
                    chunk::<u8, 8>(rows_src, at + stride),
                    chunk::<u8, 8>(rows_src, at + 2 * stride),
                    chunk::<u8, 8>(rows_src, at + 3 * stride),
                    chunk::<u8, 8>(rows_src, at + 4 * stride),
                    chunk::<u8, 8>(rows_src, at + 5 * stride),
                ) else {
                    return;
                };
                let pair = |a: &[u8; 8], b: &[u8; 8]| _mm_unpacklo_epi8(load64(a), load64(b));
                let v = combine!(pair(b, c), pair(d, e), pair(a, f), ky);
                let mut out = [0u8; 8];
                store64(&mut out, v);
                put(dst, to + r * ds + x, step, out);
            }
        }
    }
}
