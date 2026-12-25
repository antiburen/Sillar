//! Prediccion desde un fotograma anterior (RFC 6386, secciones 18.1 a 18.3).

use crate::frame::{BORDER, Plane};
use crate::tables::{BILINEAR, SIXTAP};

/// Copia en `dst` el bloque de `w` x `h` en (x, y) desplazado `(dx, dy)` octavos de pixel en `src`.
/// Fuera de la imagen se repite el filo, por lejos que apunte el vector.
#[allow(clippy::too_many_arguments)]
pub(crate) fn predict(dst: &mut Plane, src: &Plane, x: usize, y: usize, w: usize, h: usize, dx: i32, dy: i32, bilinear: bool) {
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
        for r in 0..h {
            dst.buf[to + r * ds..to + r * ds + w].copy_from_slice(&src.buf[from + r * s..from + r * s + w]);
        }
        return;
    }
    let taps = if bilinear { &BILINEAR } else { &SIXTAP };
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
