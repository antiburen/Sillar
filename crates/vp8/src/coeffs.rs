//! Coeficientes de un bloque de 4x4 (RFC 6386, seccion 13), ya multiplicados por el cuantizador.

use crate::boolean::Bool;

const BANDS: [usize; 17] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7, 0];
const ZIGZAG: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
const CAT3: [u8; 3] = [173, 148, 140];
const CAT4: [u8; 4] = [176, 155, 140, 135];
const CAT5: [u8; 5] = [180, 157, 141, 134, 130];
const CAT6: [u8; 11] = [254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129];

/// Lee un bloque desde la posicion `first` y devuelve donde termina (`first` si no hay ninguno).
/// `ty` es la clase de bloque: 0 luma sin DC, 1 los DC, 2 color, 3 luma entera.
#[allow(clippy::too_many_arguments)]
pub(crate) fn read_coefs(t: &mut Bool, probs: &[u8; 1056], ty: usize, ctx0: usize, first: usize, dcq: i32, acq: i32, out: &mut [i16; 16]) -> usize {
    // El decodificador, en una copia local: asi vive en registros.
    let mut br = *t;
    let end = coefficients(&mut br, probs, ty, ctx0, first, dcq, acq, out);
    *t = br;
    end
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn coefficients(t: &mut Bool, probs: &[u8; 1056], ty: usize, ctx0: usize, first: usize, dcq: i32, acq: i32, out: &mut [i16; 16]) -> usize {
    // Las once probabilidades de cada banda y contexto.
    let (sets, _) = probs.as_chunks::<11>();
    let pr = |n: usize, ctx: usize| -> &[u8; 11] { &sets[((ty * 8 + BANDS[n]) * 3 + ctx).min(sets.len() - 1)] };
    let mut n = first;
    let mut p = pr(n, ctx0);
    while n < 16 {
        if !t.get(p[0]) {
            return n;
        }
        while !t.get(p[1]) {
            n += 1;
            if n == 16 {
                return 16;
            }
            p = pr(n, 0);
        }
        let v: i32;
        let next_ctx;
        if !t.get(p[2]) {
            v = 1;
            next_ctx = 1;
        } else {
            next_ctx = 2;
            if !t.get(p[3]) {
                v = if !t.get(p[4]) { 2 } else { 3 + t.bit(p[5]) as i32 };
            } else if !t.get(p[6]) {
                if !t.get(p[7]) {
                    v = 5 + t.bit(159) as i32;
                } else {
                    let a = t.bit(165) as i32;
                    v = 7 + 2 * a + t.bit(145) as i32;
                }
            } else {
                let b1 = t.bit(p[8]);
                let b0 = t.bit(p[9 + b1 as usize]);
                let (tab, base): (&[u8], i32) = match 2 * b1 + b0 {
                    0 => (&CAT3, 11),
                    1 => (&CAT4, 19),
                    2 => (&CAT5, 35),
                    _ => (&CAT6, 67),
                };
                let mut e = 0i32;
                for &pp in tab {
                    e = (e << 1) | t.bit(pp) as i32;
                }
                v = base + e;
            }
        }
        let neg = t.flag();
        let q = if n == 0 { dcq } else { acq };
        out[ZIGZAG[n] & 15] = (if neg { -v } else { v }).wrapping_mul(q) as i16;
        n += 1;
        p = pr(n.min(16), next_ctx);
    }
    16
}
