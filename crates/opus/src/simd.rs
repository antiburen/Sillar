//! Nucleos AVX2 de CELT: las mariposas de la FFT y el filtro de peine. Las mismas operaciones que
//! las versiones escalares, en el mismo orden: dan las mismas muestras.

#[cfg(target_arch = "x86_64")]
use sillar_arch::simd;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

sillar_arch::simd_fn! {
    /// Las mariposas de radix `p` (4, 3 o 2) de un bloque de `p * m` complejos de la FFT de CELT,
    /// de ocho en ocho y lo que sobra de cuatro en cuatro. Las partes reales van en `re`, las
    /// imaginarias en `im` y los giros de la rama `q`, en `twr` y `twi` desde `(q - 1) * m`.
    /// Devuelve cuantas ha hecho; las demas (y otros radix), quien llama.
    pub(crate) fn fft_butterflies(Avx2; p: usize, m: usize, re: &mut [f32], im: &mut [f32], twr: &[f32], twi: &[f32]) -> usize {
        let mut k = 0;
        // Las mismas mariposas con dos anchos: `$w` valores, con las instrucciones que
        // cargan, guardan y operan registros de ese ancho.
        macro_rules! vectors {
            ($w:literal, $load:path, $store:path, $add:ident, $sub:ident, $mul:ident, $xor:ident, $set:ident) => {
                macro_rules! load {
                    ($s:expr, $at:expr) => {
                        $load($s[$at..$at + $w].first_chunk::<$w>().unwrap_or(&[0.0; $w]))
                    };
                }
                macro_rules! store {
                    ($s:expr, $at:expr, $v:expr) => {
                        if let Some(d) = $s[$at..$at + $w].first_chunk_mut::<$w>() {
                            $store(d, $v);
                        }
                    };
                }
                // La rama `q` ya girada, como (reales, imaginarias).
                macro_rules! leg {
                    ($q:expr) => {{
                        let (ar, ai) = (load!(re, $q * m + k), load!(im, $q * m + k));
                        let (wr, wi) = (load!(twr, ($q - 1) * m + k), load!(twi, ($q - 1) * m + k));
                        ($sub($mul(ar, wr), $mul(ai, wi)), $add($mul(ar, wi), $mul(ai, wr)))
                    }};
                }
                macro_rules! put {
                    ($q:expr, $r:expr, $i:expr) => {{
                        store!(re, $q * m + k, $r);
                        store!(im, $q * m + k, $i);
                    }};
                }
                while p == 4 && k + $w <= m {
                    let (a0r, a0i) = (load!(re, k), load!(im, k));
                    let ((a1r, a1i), (a2r, a2i), (a3r, a3i)) = (leg!(1), leg!(2), leg!(3));
                    let (t0r, t0i) = ($add(a0r, a2r), $add(a0i, a2i));
                    let (t1r, t1i) = ($sub(a0r, a2r), $sub(a0i, a2i));
                    let (t2r, t2i) = ($add(a1r, a3r), $add(a1i, a3i));
                    // `i * (a1 - a3)`: cambiadas las partes, la real negada.
                    let (t3r, t3i) = ($xor($sub(a1i, a3i), $set(-0.0)), $sub(a1r, a3r));
                    put!(0, $add(t0r, t2r), $add(t0i, t2i));
                    put!(2, $sub(t0r, t2r), $sub(t0i, t2i));
                    put!(1, $add(t1r, t3r), $add(t1i, t3i));
                    put!(3, $sub(t1r, t3r), $sub(t1i, t3i));
                    k += $w;
                }
                while p == 3 && k + $w <= m {
                    let half = $set(0.5);
                    let s3 = $set(0.866_025_4);
                    let (a0r, a0i) = (load!(re, k), load!(im, k));
                    let ((a1r, a1i), (a2r, a2i)) = (leg!(1), leg!(2));
                    let (sr, si) = ($add(a1r, a2r), $add(a1i, a2i));
                    let (dr, di) = ($sub(a1r, a2r), $sub(a1i, a2i));
                    let (mr, mi) = ($sub(a0r, $mul(sr, half)), $sub(a0i, $mul(si, half)));
                    // `i * (d * S3)`: cambiadas las partes, la real negada.
                    let (jr, ji) = ($xor($mul(di, s3), $set(-0.0)), $mul(dr, s3));
                    put!(0, $add(a0r, sr), $add(a0i, si));
                    put!(1, $add(mr, jr), $add(mi, ji));
                    put!(2, $sub(mr, jr), $sub(mi, ji));
                    k += $w;
                }
                while p == 2 && k + $w <= m {
                    let (a0r, a0i) = (load!(re, k), load!(im, k));
                    let (a1r, a1i) = leg!(1);
                    put!(0, $add(a0r, a1r), $add(a0i, a1i));
                    put!(1, $sub(a0r, a1r), $sub(a0i, a1i));
                    k += $w;
                }
            };
        }
        {
            vectors!(8, simd::load_f32x8, simd::store_f32x8, _mm256_add_ps, _mm256_sub_ps, _mm256_mul_ps, _mm256_xor_ps, _mm256_set1_ps);
        }
        {
            vectors!(4, simd::load_f32x4, simd::store_f32x4, _mm_add_ps, _mm_sub_ps, _mm_mul_ps, _mm_xor_ps, _mm_set1_ps);
        }
        k
    }
}

sillar_arch::simd_fn! {
    /// Un tramo del filtro de peine de CELT de ocho en ocho muestras, con `src` desde dos antes de la de
    /// hace un periodo: las mismas sumas en el mismo orden. Devuelve las que ha hecho.
    pub(crate) fn comb_run(Avx2; cur: &mut [f32], src: &[f32], g: &[f32; 3]) -> usize {
        let [g10, g11, g12] = [_mm256_set1_ps(g[0]), _mm256_set1_ps(g[1]), _mm256_set1_ps(g[2])];
        let mut done = 0;
        for x in cur.as_chunks_mut::<8>().0 {
            // Las ocho de hace un periodo y las de dos antes a dos despues de cada una.
            let Some(s) = src.get(done..).and_then(|s| s.first_chunk::<12>()) else { break };
            macro_rules! at {
                ($q:literal) => {
                    simd::load_f32x8(s[$q..].first_chunk::<8>().unwrap_or(&[0.0; 8]))
                };
            }
            let mut y = _mm256_add_ps(simd::load_f32x8(x), _mm256_mul_ps(g10, at!(2)));
            y = _mm256_add_ps(y, _mm256_mul_ps(g11, at!(1)));
            y = _mm256_add_ps(y, _mm256_mul_ps(g11, at!(3)));
            y = _mm256_add_ps(y, _mm256_mul_ps(g12, at!(0)));
            y = _mm256_add_ps(y, _mm256_mul_ps(g12, at!(4)));
            simd::store_f32x8(x, y);
            done += 8;
        }
        done
    }
}
