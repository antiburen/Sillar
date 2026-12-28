//! Transformadas inversas (RFC 6386, seccion 14) y suma del residuo a la prediccion.

use sillar_arch::simd::Ssse3;

use crate::transform_simd;

/// Walsh-Hadamard de los DC de los dieciseis bloques de luma.
pub(crate) fn inv_wht(i: &[i16; 16], o: &mut [i16; 16]) {
    let mut tmp = [0i32; 16];
    for c in 0..4 {
        let a1 = i[c] as i32 + i[12 + c] as i32;
        let b1 = i[4 + c] as i32 + i[8 + c] as i32;
        let c1 = i[4 + c] as i32 - i[8 + c] as i32;
        let d1 = i[c] as i32 - i[12 + c] as i32;
        tmp[c] = a1 + b1;
        tmp[4 + c] = c1 + d1;
        tmp[8 + c] = a1 - b1;
        tmp[12 + c] = d1 - c1;
    }
    for r in 0..4 {
        let t = &tmp[r * 4..r * 4 + 4];
        let a1 = t[0] + t[3];
        let b1 = t[1] + t[2];
        let c1 = t[1] - t[2];
        let d1 = t[0] - t[3];
        o[r * 4] = ((a1 + b1 + 3) >> 3) as i16;
        o[r * 4 + 1] = ((c1 + d1 + 3) >> 3) as i16;
        o[r * 4 + 2] = ((a1 - b1 + 3) >> 3) as i16;
        o[r * 4 + 3] = ((d1 - c1 + 3) >> 3) as i16;
    }
}

/// La transformada del coseno: la primera pasada deja enteros de 16 bits, como la referencia.
fn idct_add(c: &[i16; 16], dst: &mut [u8], stride: usize, base: usize) {
    const S: i32 = 35468;
    const C: i32 = 20091;
    let mut tmp = [0i32; 16];
    for i in 0..4 {
        let (i0, i4, i8, i12) = (c[i] as i32, c[4 + i] as i32, c[8 + i] as i32, c[12 + i] as i32);
        let a1 = i0 + i8;
        let b1 = i0 - i8;
        let c1 = ((i4 * S) >> 16) - (i12 + ((i12 * C) >> 16));
        let d1 = (i4 + ((i4 * C) >> 16)) + ((i12 * S) >> 16);
        tmp[i] = (a1 + d1) as i16 as i32;
        tmp[12 + i] = (a1 - d1) as i16 as i32;
        tmp[4 + i] = (b1 + c1) as i16 as i32;
        tmp[8 + i] = (b1 - c1) as i16 as i32;
    }
    for r in 0..4 {
        let t = &tmp[r * 4..r * 4 + 4];
        let a1 = t[0] + t[2];
        let b1 = t[0] - t[2];
        let c1 = ((t[1] * S) >> 16) - (t[3] + ((t[3] * C) >> 16));
        let d1 = (t[1] + ((t[1] * C) >> 16)) + ((t[3] * S) >> 16);
        let row = [(a1 + d1 + 4) >> 3, (b1 + c1 + 4) >> 3, (b1 - c1 + 4) >> 3, (a1 - d1 + 4) >> 3];
        let o = base + r * stride;
        for (p, v) in dst[o..o + 4].iter_mut().zip(row) {
            *p = (*p as i32 + v).clamp(0, 255) as u8;
        }
    }
}

/// Suma el residuo de un bloque de 4x4 en `dst[base..]`; sin `full` solo tiene el DC.
#[inline]
pub(crate) fn add_block(c: &[i16; 16], dst: &mut [u8], stride: usize, base: usize, full: bool, simd: Option<Ssse3>) {
    if !full {
        if c[0] == 0 {
            return;
        }
        let dc = (c[0] as i32 + 4) >> 3;
        if let Some(t) = simd {
            return transform_simd::dc_add(t, dc, dst, stride, base);
        }
        for r in 0..4 {
            let o = base + r * stride;
            for p in &mut dst[o..o + 4] {
                *p = (*p as i32 + dc).clamp(0, 255) as u8;
            }
        }
    } else {
        match simd {
            Some(t) => transform_simd::idct_add(t, c, dst, stride, base),
            None => idct_add(c, dst, stride, base),
        }
    }
}

// Comparan con SSSE3: solo hay con que comparar en x86_64.
#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;

    /// La transformada con SSE da los mismos bytes que la escalar, tambien con coeficientes que desbordan.
    #[test]
    fn wide_transform_matches_the_scalar_one() {
        let t = Ssse3::detect().expect("la comparacion necesita SSSE3");
        let mut seed = 0xBB67_AE85_84CA_A73Bu64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..20_000 {
            let span = [64, 2048, 65536][round % 3];
            let mut c = [0i16; 16];
            for v in c.iter_mut().take(1 + round % 16) {
                *v = (next() % span) as i64 as i16;
                if span < 65536 {
                    *v -= (span / 2) as i16;
                }
            }
            let mut plain: Vec<u8> = (0..64).map(|_| next() as u8).collect();
            let mut wide = plain.clone();
            add_block(&c, &mut plain, 8, 9, true, None);
            add_block(&c, &mut wide, 8, 9, true, Some(t));
            assert!(plain == wide, "vuelta {round}: {c:?}");
            // Con solo el DC, el atajo da lo mismo que la transformada.
            if c[1..] == [0; 15] {
                add_block(&c, &mut plain, 8, 9, false, None);
                add_block(&c, &mut wide, 8, 9, true, Some(t));
                assert!(plain == wide, "solo DC, vuelta {round}: {c:?}");
            }
        }
    }
}
