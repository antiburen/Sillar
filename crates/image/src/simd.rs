//! Filtros PNG y paso a RGBA con SIMD. Cada funcion da exactamente lo mismo que su version escalar
//! de `png.rs`, que es la referencia y el camino en una CPU sin SSSE3.

use sillar_arch::simd::Ssse3;
#[cfg(target_arch = "x86_64")]
use sillar_arch::simd::{self, chunk, chunk_mut};
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

// Macros y no funciones: las intrinsecas solo son seguras dentro de las funciones de `simd_fn!`.

/// El pixel de `$n` bytes en `$at`, en los bytes bajos. Si caben cuatro los carga: el de mas no se usa.
macro_rules! pixel {
    ($s:expr, $at:expr, $n:expr) => {{
        let mut w = [0u8; 4];
        match chunk::<u8, 4>($s, $at) {
            Some(c) => w = *c,
            None => w[..$n].copy_from_slice(&$s[$at..$at + $n]),
        }
        _mm_cvtsi32_si128(i32::from_le_bytes(w))
    }};
}

macro_rules! put {
    ($s:expr, $at:expr, $n:expr, $v:expr) => {
        $s[$at..$at + $n].copy_from_slice(&_mm_cvtsi128_si32($v).to_le_bytes()[..$n])
    };
}

sillar_arch::simd_fn! {
    fn sub<const N: usize>(Ssse3; row: &mut [u8]) {
        let mut a = _mm_setzero_si128();
        let mut i = 0;
        while i + N <= row.len() {
            a = _mm_add_epi8(pixel!(row, i, N), a);
            put!(row, i, N, a);
            i += N;
        }
    }
}

sillar_arch::simd_fn! {
    fn average<const N: usize>(Ssse3; row: &mut [u8], prev: &[u8]) {
        let one = _mm_set1_epi8(1);
        let mut a = _mm_setzero_si128();
        let mut i = 0;
        while i + N <= row.len() {
            let b = pixel!(prev, i, N);
            // `pavgb` redondea hacia arriba y el filtro hacia abajo.
            let half = _mm_sub_epi8(_mm_avg_epu8(a, b), _mm_and_si128(_mm_xor_si128(a, b), one));
            a = _mm_add_epi8(pixel!(row, i, N), half);
            put!(row, i, N, a);
            i += N;
        }
    }
}

sillar_arch::simd_fn! {
    fn paeth<const N: usize>(Ssse3; row: &mut [u8], prev: &[u8]) {
        let zero = _mm_setzero_si128();
        // Izquierda y arriba a la izquierda, en 16 bits.
        let (mut a, mut c) = (zero, zero);
        let mut i = 0;
        while i + N <= row.len() {
            let b = _mm_unpacklo_epi8(pixel!(prev, i, N), zero);
            let (pa, pb) = (_mm_sub_epi16(b, c), _mm_sub_epi16(a, c));
            let pc = _mm_abs_epi16(_mm_add_epi16(pa, pb));
            let (pa, pb) = (_mm_abs_epi16(pa), _mm_abs_epi16(pb));
            // El primero de a, b y c con la distancia minima, como en la especificacion.
            let least = _mm_min_epi16(pa, _mm_min_epi16(pb, pc));
            let is_a = _mm_cmpeq_epi16(least, pa);
            let is_b = _mm_cmpeq_epi16(least, pb);
            let b_or_c = _mm_or_si128(_mm_and_si128(is_b, b), _mm_andnot_si128(is_b, c));
            let predicted = _mm_or_si128(_mm_and_si128(is_a, a), _mm_andnot_si128(is_a, b_or_c));
            let out = _mm_add_epi8(pixel!(row, i, N), _mm_packus_epi16(predicted, predicted));
            put!(row, i, N, out);
            a = _mm_unpacklo_epi8(out, zero);
            c = b;
            i += N;
        }
    }
}

/// Deshace el filtro `f` de una fila de pixeles de `bpp` bytes. `false` si no lo trata (la fila queda
/// como estaba). `row` y `prev` miden lo mismo, un multiplo de `bpp`.
pub(crate) fn unfilter(t: Ssse3, f: u8, row: &mut [u8], prev: &[u8], bpp: usize) -> bool {
    match (f, bpp) {
        (1, 3) => sub::<3>(t, row),
        (1, 4) => sub::<4>(t, row),
        (3, 3) => average::<3>(t, row, prev),
        (3, 4) => average::<4>(t, row, prev),
        (4, 3) => paeth::<3>(t, row, prev),
        (4, 4) => paeth::<4>(t, row, prev),
        _ => return false,
    }
    true
}

sillar_arch::simd_fn! {
    /// RGB opaco a RGBA. Devuelve los pixeles hechos (de cuatro en cuatro).
    fn expand(Ssse3; src: &[u8], dst: &mut [u8]) -> usize {
        let spread = _mm_setr_epi8(0, 1, 2, -1, 3, 4, 5, -1, 6, 7, 8, -1, 9, 10, 11, -1);
        let opaque = _mm_set1_epi32(i32::from_le_bytes([0, 0, 0, 255]));
        let mut n = 0;
        while let (Some(s), Some(d)) = (chunk::<u8, 16>(src, n * 3), chunk_mut::<u8, 16>(dst, n * 4)) {
            simd::store128(d, _mm_or_si128(_mm_shuffle_epi8(simd::load128(s), spread), opaque));
            n += 4;
        }
        n
    }
}

sillar_arch::simd_fn! {
    /// RGBA a RGBA premultiplicado, como `premul`. Devuelve los pixeles hechos (de cuatro en cuatro).
    fn multiply(Ssse3; src: &[u8], dst: &mut [u8]) -> usize {
        let zero = _mm_setzero_si128();
        // El alfa de cada uno de los dos pixeles, repetido en sus cuatro canales de 16 bits; el propio alfa
        // se multiplica por 255 y queda como estaba.
        let low = _mm_setr_epi8(3, -1, 3, -1, 3, -1, -1, -1, 7, -1, 7, -1, 7, -1, -1, -1);
        let high = _mm_setr_epi8(11, -1, 11, -1, 11, -1, -1, -1, 15, -1, 15, -1, 15, -1, -1, -1);
        let keep = _mm_setr_epi16(0, 0, 0, 255, 0, 0, 0, 255);
        let (half, one) = (_mm_set1_epi16(127), _mm_set1_epi16(1));
        macro_rules! scale {
            ($v:expr, $alpha:expr) => {{
                let t = _mm_add_epi16(_mm_mullo_epi16($v, _mm_or_si128($alpha, keep)), half);
                // t / 255 exacto para t < 65536 - 256.
                _mm_srli_epi16(_mm_add_epi16(_mm_add_epi16(t, one), _mm_srli_epi16(t, 8)), 8)
            }};
        }
        let mut n = 0;
        while let (Some(s), Some(d)) = (chunk::<u8, 16>(src, n * 4), chunk_mut::<u8, 16>(dst, n * 4)) {
            let v = simd::load128(s);
            // Los cuatro opacos: tal cual.
            if _mm_movemask_epi8(_mm_cmpeq_epi8(v, _mm_set1_epi8(-1))) & 0x8888 == 0x8888 {
                simd::store128(d, v);
            } else {
                let a = scale!(_mm_unpacklo_epi8(v, zero), _mm_shuffle_epi8(v, low));
                let b = scale!(_mm_unpackhi_epi8(v, zero), _mm_shuffle_epi8(v, high));
                simd::store128(d, _mm_packus_epi16(a, b));
            }
            n += 4;
        }
        n
    }
}

/// Los primeros pixeles de una fila RGB opaca, ya en RGBA; devuelve cuantos.
pub(crate) fn rgb_to_rgba(t: Ssse3, src: &[u8], dst: &mut [u8]) -> usize {
    expand(t, src, dst)
}

/// Los primeros pixeles de una fila RGBA, ya premultiplicados; devuelve cuantos.
pub(crate) fn premultiply(t: Ssse3, src: &[u8], dst: &mut [u8]) -> usize {
    multiply(t, src, dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::common::premul;
    use crate::png;

    /// Lo que no puede hacer su trabajo lo dice para `cargo x probar`: `println!` lo retiene el arnes
    /// y contaria como superado.
    fn omitida(motivo: impl std::fmt::Display) {
        let prueba = std::thread::current().name().unwrap_or("?").to_string();
        let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("OMITIDA {prueba}: {motivo}\n").as_bytes());
    }

    /// Bytes repetibles, con muchos extremos (donde los filtros dan la vuelta y empatan).
    fn bytes(seed: u32, n: usize) -> Vec<u8> {
        let mut x = seed.wrapping_mul(2_654_435_761) | 1;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                match x >> 29 {
                    0 => 0,
                    1 => 255,
                    2 => 128,
                    _ => x as u8,
                }
            })
            .collect()
    }

    #[test]
    fn filters_match_scalar() {
        let Some(t) = Ssse3::detect() else {
            omitida("sin SSSE3");
            return;
        };
        for bpp in [3, 4] {
            for f in [1, 3, 4] {
                for pixels in 0..=70 {
                    for seed in 0..40 {
                        let (mut fast, prev) = (bytes(seed * 71 + pixels as u32, pixels * bpp), bytes(seed * 131 + 7, pixels * bpp));
                        let mut slow = fast.clone();
                        assert!(unfilter(t, f, &mut fast, &prev, bpp));
                        assert!(png::unfilter(f, &mut slow, &prev, bpp).is_ok());
                        assert_eq!(fast, slow, "filtro {f}, bpp {bpp}, {pixels} pixeles, semilla {seed}");
                    }
                }
            }
        }
        // Los demas quedan para la version escalar, sin tocar la fila.
        let mut row = vec![9; 12];
        assert!(!unfilter(t, 2, &mut row, &[1; 12], 4) && !unfilter(t, 4, &mut row, &[1; 12], 6));
        assert_eq!(row, vec![9; 12]);
    }

    #[test]
    fn premultiply_matches_every_pair() {
        let Some(t) = Ssse3::detect() else {
            omitida("sin SSSE3");
            return;
        };
        // Todo color con todo alfa, en cada uno de los tres canales.
        let src: Vec<u8> = (0..=255u8).flat_map(|a| (0..=255u8).flat_map(move |c| [c, c.wrapping_add(85), c.wrapping_add(170), a])).collect();
        let mut dst = vec![0; src.len()];
        assert_eq!(premultiply(t, &src, &mut dst), src.len() / 4);
        for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact(4)) {
            assert_eq!(d, [premul(s[0], s[3]), premul(s[1], s[3]), premul(s[2], s[3]), s[3]], "{s:?}");
        }
    }

    #[test]
    fn rgb_expands_in_every_length() {
        let Some(t) = Ssse3::detect() else {
            omitida("sin SSSE3");
            return;
        };
        for n in 0..50 {
            let src = bytes(n as u32, n * 3);
            let mut dst = vec![7; n * 4];
            let done = rgb_to_rgba(t, &src, &mut dst);
            // Lo que queda es el final de la fila, que no llena una carga.
            assert!(done <= n && n - done < 6, "{n}: {done}");
            for (i, d) in dst.chunks_exact(4).enumerate() {
                if i < done {
                    assert_eq!(d, [src[3 * i], src[3 * i + 1], src[3 * i + 2], 255]);
                } else {
                    assert_eq!(d, [7; 4]);
                }
            }
        }
    }
}
