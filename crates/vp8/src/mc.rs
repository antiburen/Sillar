//! Prediccion desde un fotograma anterior (RFC 6386, secciones 18.1 a 18.3).

use sillar_arch::simd::Ssse3;

use crate::frame::{BORDER, Plane};
use crate::mc_simd;
use crate::tables::{BILINEAR, SIXTAP};

/// Copia en `dst` el bloque de `w` x `h` en (x, y) desplazado `(dx, dy)` octavos de pixel en `src`.
/// Fuera de la imagen se repite el filo, por lejos que apunte el vector.
#[allow(clippy::too_many_arguments)]
pub(crate) fn predict(dst: &mut Plane, src: &Plane, x: usize, y: usize, w: usize, h: usize, dx: i32, dy: i32, bilinear: bool, simd: Option<Ssse3>) {
    // Con el origen acotado al borde el resultado es el mismo: todo lo que se leeria es el filo.
    let lo = -(BORDER as i32) + 3;
    let sx = (x as i32 + (dx >> 3)).clamp(lo, (src.width + BORDER - w - 3) as i32);
    let sy = (y as i32 + (dy >> 3)).clamp(lo, (src.height + BORDER - h - 3) as i32);
    let s = src.stride;
    let from = ((sy + BORDER as i32) * s as i32 + sx + BORDER as i32) as usize;
    let (fx, fy) = ((dx & 7) as usize, (dy & 7) as usize);
    let to = dst.at(x, y);
    let ds = dst.stride;
    if fx == 0 && fy == 0 {
        match w {
            16 => copy::<16>(&mut dst.buf, to, ds, &src.buf, from, s, h),
            8 => copy::<8>(&mut dst.buf, to, ds, &src.buf, from, s, h),
            _ => copy::<4>(&mut dst.buf, to, ds, &src.buf, from, s, h),
        }
        return;
    }
    let taps = if bilinear { &BILINEAR } else { &SIXTAP };
    if let Some(t) = simd {
        mc_simd::filter_block(t, &mut dst.buf, to, ds, &src.buf, from, s, w, h, &taps[fx], &taps[fy]);
        return;
    }
    // Primera pasada en horizontal, con las filas de mas que necesita la vertical.
    let mut mid = [0u8; 16 * 21];
    let top = from - 2 * s;
    for r in 0..h + 5 {
        filter(&mut mid[r * 16..r * 16 + w], &src.buf, top + r * s, 1, &taps[fx]);
    }
    for r in 0..h {
        filter(&mut dst.buf[to + r * ds..to + r * ds + w], &mid, (r + 2) * 16, 16, &taps[fy]);
    }
}

/// `h` filas de `W` pixeles, con el ancho fijo para que cada fila sea una carga y un almacen.
#[inline]
fn copy<const W: usize>(dst: &mut [u8], to: usize, ds: usize, src: &[u8], from: usize, ss: usize, h: usize) {
    for r in 0..h {
        let (Some(a), Some(b)) =
            (src.get(from + r * ss..).and_then(|s| s.first_chunk::<W>()), dst.get_mut(to + r * ds..).and_then(|d| d.first_chunk_mut::<W>()))
        else {
            return;
        };
        *b = *a;
    }
}

/// Una fila filtrada con los seis coeficientes a lo largo de `step`.
#[inline]
fn filter(out: &mut [u8], src: &[u8], at: usize, step: usize, t: &[i16; 6]) {
    if t[2] == 128 {
        out.copy_from_slice(&src[at..at + out.len()]);
        return;
    }
    for (i, o) in out.iter_mut().enumerate() {
        let p = at + i;
        let s = |k: usize| src[p + k * step - 2 * step] as i32;
        let v = s(0) * t[0] as i32 + s(1) * t[1] as i32 + s(2) * t[2] as i32 + s(3) * t[3] as i32 + s(4) * t[4] as i32 + s(5) * t[5] as i32;
        *o = ((v + 64) >> 7).clamp(0, 255) as u8;
    }
}

// Comparan con SSSE3: solo hay con que comparar en x86_64.
#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;
    use crate::frame::Frame;

    /// La prediccion con SSSE3 da los mismos bytes que la escalar, con cada tamano de bloque, cada fraccion de
    /// vector y vectores que se salen de la imagen.
    #[test]
    fn wide_prediction_matches_the_scalar_one() {
        let t = Ssse3::detect().expect("la comparacion necesita SSSE3");
        let mut seed = 0x6A09_E667_F3BC_C908u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut from = Frame::new(3, 3);
        // Valores extremos a menudo: son los que saturan.
        for p in &mut from.y.buf {
            *p = match next() % 4 {
                0 => 0,
                1 => 255,
                _ => next() as u8,
            };
        }
        from.y.extend();
        let (mut plain, mut wide) = (Frame::new(3, 3), Frame::new(3, 3));
        for round in 0..6000 {
            let size = [16, 8, 4][round % 3];
            let (x, y) = ((next() % 3) as usize * size, (next() % 3) as usize * size);
            let reach = if round % 7 == 0 { 2000 } else { 80 };
            let (dx, dy) = ((next() % (2 * reach)) as i32 - reach as i32, (next() % (2 * reach)) as i32 - reach as i32);
            let bilinear = round % 4 == 0;
            predict(&mut plain.y, &from.y, x, y, size, size, dx, dy, bilinear, None);
            predict(&mut wide.y, &from.y, x, y, size, size, dx, dy, bilinear, Some(t));
            assert!(plain.y.buf == wide.y.buf, "vuelta {round}: {size} en ({x}, {y}) desplazado ({dx}, {dy}) bilineal {bilinear}");
        }
    }
}
