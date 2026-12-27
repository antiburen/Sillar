//! La perturbacion contra huellas de los pixeles que lee un script (2D o WebGL). La clave de
//! sesion y de sitio la pone `sillar-webapi`; aqui solo esta la cuenta, que pasa por cada pixel
//! leido y por eso hace de ocho en ocho cuando la CPU tiene AVX2.

const C1: u64 = 0xbf58_476d_1ce4_e5b9;
const C2: u64 = 0x94d0_49bb_1331_11eb;

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(C1);
    z = (z ^ (z >> 27)).wrapping_mul(C2);
    z ^ (z >> 31)
}

/// El sitio del primer pixel de la fila `row`: `x` en los 32 bits de arriba e `y` en los de abajo.
/// El pixel siguiente de la fila esta `1 << 32` mas alla.
fn place(x0: i32, y0: i32, row: usize) -> u64 {
    (x0 as u64) << 32 | u64::from(y0.wrapping_add(row as i32) as u32)
}

#[inline]
fn one(p: &mut [u8; 4], key: u64, at: u64) {
    if p[3] == 0 {
        return;
    }
    let h = mix(key ^ mix(at ^ (u64::from(u32::from_le_bytes(*p)) << 17)));
    if h & 31 == 0 {
        p[((h >> 5) % 3) as usize] ^= 1;
    }
}

fn pixels(row: &mut [[u8; 4]], key: u64, mut at: u64) {
    for p in row {
        one(p, key, at);
        at = at.wrapping_add(1 << 32);
    }
}

/// Perturbacion minima y estable de pixeles leidos (RGBA sin premultiplicar): en uno de cada
/// 32 pixeles visibles, segun la clave, el contenido y su posicion, cambia el bit menos
/// significativo de un canal de color. El mismo dibujo da el mismo resultado en el mismo sitio
/// y sesion, y otro distinto en otro sitio o en otra sesion; ningun color cambia en mas de 1.
/// Las filas miden `width` pixeles y la primera empieza en (`x0`, `y0`).
pub fn perturb(rgba: &mut [u8], key: u64, x0: i32, y0: i32, width: u32) {
    #[cfg(target_arch = "x86_64")]
    if let Some(token) = sillar_arch::simd::Avx2::detect() {
        return by_eight(token, rgba, key, x0, y0, width);
    }
    by_one(rgba, key, x0, y0, width);
}

fn by_one(rgba: &mut [u8], key: u64, x0: i32, y0: i32, width: u32) {
    let rows = rgba.as_chunks_mut::<4>().0.chunks_mut(width.max(1) as usize);
    for (j, row) in rows.enumerate() {
        pixels(row, key, place(x0, y0, j));
    }
}

#[cfg(target_arch = "x86_64")]
sillar_arch::simd_fn! {
    /// Lo mismo que `by_one` con dos vectores de cuatro pixeles a la vez, que se solapan en la
    /// CPU. El vector solo decide que pixeles se tocan (uno de cada 32): esos los hace `one`.
    fn by_eight(Avx2; rgba: &mut [u8], key: u64, x0: i32, y0: i32, width: u32) {
        use std::arch::x86_64::*;
        // Macros y no funciones: las intrinsecas solo son seguras dentro de `simd_fn!`.
        // El producto de 64 bits, que AVX2 no tiene, con tres productos de 32.
        macro_rules! times {
            ($a:expr, $c:expr) => {{
                let a = $a;
                let low = _mm256_set1_epi64x(($c & 0xFFFF_FFFF) as i64);
                let high = _mm256_set1_epi64x(($c >> 32) as i64);
                let cross = _mm256_add_epi64(
                    _mm256_mul_epu32(_mm256_srli_epi64::<32>(a), low),
                    _mm256_mul_epu32(a, high),
                );
                _mm256_add_epi64(_mm256_mul_epu32(a, low), _mm256_slli_epi64::<32>(cross))
            }};
        }
        macro_rules! mix {
            ($z:expr) => {{
                let z = $z;
                let z = times!(_mm256_xor_si256(z, _mm256_srli_epi64::<30>(z)), C1);
                let z = times!(_mm256_xor_si256(z, _mm256_srli_epi64::<27>(z)), C2);
                _mm256_xor_si256(z, _mm256_srli_epi64::<31>(z))
            }};
        }
        let zero = _mm256_setzero_si256();
        let keys = _mm256_set1_epi64x(key as i64);
        let step = _mm256_set1_epi64x(4 << 32);
        let lanes = _mm256_set_epi64x(3 << 32, 2 << 32, 1 << 32, 0);
        let rows = rgba.as_chunks_mut::<4>().0.chunks_mut(width.max(1) as usize);
        for (j, row) in rows.enumerate() {
            let first = place(x0, y0, j);
            let mut at = _mm256_add_epi64(_mm256_set1_epi64x(first as i64), lanes);
            let (eights, tail) = row.as_chunks_mut::<8>();
            // Pixeles de la fila ya hechos.
            let mut done = 0u64;
            for eight in eights {
                let (halves, _) = eight.as_flattened().as_chunks::<16>();
                let a = _mm256_cvtepu32_epi64(sillar_arch::simd::load128(&halves[0]));
                let b = _mm256_cvtepu32_epi64(sillar_arch::simd::load128(&halves[1]));
                let next = _mm256_add_epi64(at, step);
                let ha = mix!(_mm256_xor_si256(at, _mm256_slli_epi64::<17>(a)));
                let hb = mix!(_mm256_xor_si256(next, _mm256_slli_epi64::<17>(b)));
                let ha = mix!(_mm256_xor_si256(keys, ha));
                let hb = mix!(_mm256_xor_si256(keys, hb));
                at = _mm256_add_epi64(next, step);
                // Tocados: los cinco bits de abajo a cero y alfa distinto de cero.
                macro_rules! hit {
                    ($h:expr, $p:expr) => {{
                        let low = _mm256_and_si256($h, _mm256_set1_epi64x(31));
                        let low = _mm256_cmpeq_epi64(low, zero);
                        let clear = _mm256_cmpeq_epi64(_mm256_srli_epi64::<24>($p), zero);
                        let hit = _mm256_andnot_si256(clear, low);
                        _mm256_movemask_pd(_mm256_castsi256_pd(hit)) as u32
                    }};
                }
                let mut hits = hit!(ha, a) | hit!(hb, b) << 4;
                while hits != 0 {
                    let lane = hits.trailing_zeros() as usize;
                    let along = (done + lane as u64) << 32;
                    one(&mut eight[lane & 7], key, first.wrapping_add(along));
                    hits &= hits - 1;
                }
                done += 8;
            }
            pixels(tail, key, first.wrapping_add(done << 32));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La cuenta tal y como estaba, pixel a pixel y con su sitio calculado desde el indice.
    fn by_the_book(rgba: &mut [u8], key: u64, x0: i32, y0: i32, width: u32) {
        let w = width.max(1) as i64;
        for (i, p) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if p[3] == 0 {
                continue;
            }
            let x = x0 as i64 + (i as i64 % w);
            let y = y0 as i64 + (i as i64 / w);
            let content = u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as u64;
            let pos = (x as u64) << 32 | (y as u64 & 0xFFFF_FFFF);
            let h = mix(key ^ mix(pos ^ content.rotate_left(17)));
            if h & 31 == 0 {
                let ch = ((h >> 5) % 3) as usize;
                p[ch] ^= 1;
            }
        }
    }

    #[test]
    fn every_path_touches_the_same_pixels_the_same_way() {
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        // Anchos en torno a los multiplos de ocho, filas a medias, origenes en los extremos y
        // alfas a cero, a 255 y entre medias.
        let origins = [(0, 0), (-5, i32::MIN), (i32::MAX - 3, i32::MAX - 1), (7, -2)];
        let mut touched = 0;
        for width in 0..=34u32 {
            for (x0, y0) in origins {
                for alpha in 0..3 {
                    let n = width.max(1) as usize * 7 + (next() % 11) as usize;
                    let mut before: Vec<u8> = (0..n * 4).map(|_| (next() >> 24) as u8).collect();
                    for p in before.as_chunks_mut::<4>().0 {
                        match (alpha, next() % 3) {
                            (0, _) => p[3] = 255,
                            (1, 0) => p[3] = 0,
                            (2, _) => p[3] = 0,
                            _ => {}
                        }
                    }
                    let key = next();
                    let mut want = before.clone();
                    by_the_book(&mut want, key, x0, y0, width);
                    let mut plain = before.clone();
                    by_one(&mut plain, key, x0, y0, width);
                    assert_eq!(plain, want, "de uno en uno: {width} {x0} {y0} {alpha}");
                    let mut fast = before.clone();
                    perturb(&mut fast, key, x0, y0, width);
                    assert_eq!(fast, want, "el que se usa: {width} {x0} {y0} {alpha}");
                    touched += before.iter().zip(&want).filter(|(a, b)| a != b).count();
                }
            }
        }
        // Que la comparacion haya visto pixeles tocados de sobra.
        assert!(touched > 500, "solo {touched}");
    }
}
