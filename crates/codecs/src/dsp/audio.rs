//! Nucleos AVX2 de los decodificadores de audio: las mariposas de la FFT de Vorbis. Las mismas
//! operaciones que la version escalar, en el mismo orden: dan las mismas muestras.

#[cfg(target_arch = "x86_64")]
use sillar_arch::simd;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

sillar_arch::simd_fn! {
    /// Las etapas de mariposas de 1, 2 y 4 de la FFT de Vorbis (base 2, partes reales e
    /// imaginarias aparte), de dieciseis en dieciseis valores:
    /// se separan las mitades de arriba y de abajo en dos registros, se hace la misma mariposa que
    /// en la version escalar y se vuelven a juntar.
    pub(crate) fn small_stages(Avx2; re: &mut [f32], im: &mut [f32], tw_c: &[f32], tw_s: &[f32]) {
        let Some((c, s)) = tw_c.first_chunk::<7>().zip(tw_s.first_chunk::<7>()) else { return };
        // Los giros de las etapas van seguidos: el de 1, los dos de 2 y los cuatro de 4.
        let c1 = _mm256_set1_ps(c[0]);
        let s1 = _mm256_set1_ps(s[0]);
        let c2 = simd::load_f32x8(&[c[1], c[2], c[1], c[2], c[1], c[2], c[1], c[2]]);
        let s2 = simd::load_f32x8(&[s[1], s[2], s[1], s[2], s[1], s[2], s[1], s[2]]);
        let c4 = simd::load_f32x8(&[c[3], c[4], c[5], c[6], c[3], c[4], c[5], c[6]]);
        let s4 = simd::load_f32x8(&[s[3], s[4], s[5], s[6], s[3], s[4], s[5], s[6]]);
        for (re, im) in re.as_chunks_mut::<16>().0.iter_mut().zip(im.as_chunks_mut::<16>().0) {
            let (Some((ra, rb)), Some((ia, ib))) = (re.split_first_chunk_mut::<8>(), im.split_first_chunk_mut::<8>()) else { return };
            let (Some(rb), Some(ib)) = (rb.first_chunk_mut::<8>(), ib.first_chunk_mut::<8>()) else { return };
            let (mut a, mut b) = (simd::load_f32x8(ra), simd::load_f32x8(rb));
            let (mut d, mut e) = (simd::load_f32x8(ia), simd::load_f32x8(ib));
            // `$top` y `$bottom` reparten `a` y `b` en las mitades de arriba y de abajo de cada
            // bloque, y `$first` y `$second` las devuelven a su sitio.
            macro_rules! stage {
                ($c:expr, $s:expr, $top:expr, $bottom:expr, $first:expr, $second:expr) => {{
                    let (xr, yr) = ($top(a, b), $bottom(a, b));
                    let (xi, yi) = ($top(d, e), $bottom(d, e));
                    let tr = _mm256_sub_ps(_mm256_mul_ps(yr, $c), _mm256_mul_ps(yi, $s));
                    let ti = _mm256_add_ps(_mm256_mul_ps(yr, $s), _mm256_mul_ps(yi, $c));
                    let (yr, yi) = (_mm256_sub_ps(xr, tr), _mm256_sub_ps(xi, ti));
                    let (xr, xi) = (_mm256_add_ps(xr, tr), _mm256_add_ps(xi, ti));
                    (a, b) = ($first(xr, yr), $second(xr, yr));
                    (d, e) = ($first(xi, yi), $second(xi, yi));
                }};
            }
            // Bloques de 2: los pares arriba y los impares abajo.
            stage!(c1, s1, |a, b| _mm256_shuffle_ps::<0x88>(a, b), |a, b| _mm256_shuffle_ps::<0xDD>(a, b), |x, y| _mm256_unpacklo_ps(x, y), |x, y| _mm256_unpackhi_ps(x, y));
            // Bloques de 4: de dos en dos.
            stage!(c2, s2, |a, b| _mm256_shuffle_ps::<0x44>(a, b), |a, b| _mm256_shuffle_ps::<0xEE>(a, b), |x, y| _mm256_shuffle_ps::<0x44>(x, y), |x, y| _mm256_shuffle_ps::<0xEE>(x, y));
            // Bloques de 8: las mitades de 128 bits.
            stage!(c4, s4, |a, b| _mm256_permute2f128_ps::<0x20>(a, b), |a, b| _mm256_permute2f128_ps::<0x31>(a, b), |x, y| _mm256_permute2f128_ps::<0x20>(x, y), |x, y| _mm256_permute2f128_ps::<0x31>(x, y));
            simd::store_f32x8(ra, a);
            simd::store_f32x8(rb, b);
            simd::store_f32x8(ia, d);
            simd::store_f32x8(ib, e);
        }
    }
}
