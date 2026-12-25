//! Prediccion intra (RFC 6386, seccion 12). Los vecinos de fuera de la imagen estan en el borde del
//! plano (ver `Plane::intra_edges`).

use crate::modes::{B_DC, B_HD, B_HE, B_LD, B_RD, B_TM, B_VE, B_VL, B_VR, DC_PRED, H_PRED, V_PRED};

/// Modo de 16x16 o de 8x8 en `p[at..]`; `top` y `left` dicen si hay imagen encima y a la izquierda.
pub(crate) fn predict_block<const N: usize>(p: &mut [u8], stride: usize, at: usize, mode: u8, top: bool, left: bool) {
    let mut above = [0u8; N];
    above.copy_from_slice(&p[at - stride..at - stride + N]);
    let mut side = [0u8; N];
    for (i, v) in side.iter_mut().enumerate() {
        *v = p[at + i * stride - 1];
    }
    let corner = p[at - stride - 1];
    let shift = if N == 16 { 3 } else { 2 };
    match mode {
        DC_PRED => {
            let sum = |a: &[u8; N]| a.iter().map(|&v| v as u32).sum::<u32>();
            let v = match (top, left) {
                (true, true) => (sum(&above) + sum(&side) + N as u32) >> (shift + 2),
                (true, false) => (sum(&above) + (N as u32 >> 1)) >> (shift + 1),
                (false, true) => (sum(&side) + (N as u32 >> 1)) >> (shift + 1),
                _ => 128,
            } as u8;
            for r in 0..N {
                p[at + r * stride..at + r * stride + N].fill(v);
            }
        }
        V_PRED => {
            for r in 0..N {
                p[at + r * stride..at + r * stride + N].copy_from_slice(&above);
            }
        }
        H_PRED => {
            for (r, &l) in side.iter().enumerate() {
                p[at + r * stride..at + r * stride + N].fill(l);
            }
        }
        _ => {
            for (r, &l) in side.iter().enumerate() {
                for (x, &a) in p[at + r * stride..at + r * stride + N].iter_mut().zip(&above) {
                    *x = (l as i32 + a as i32 - corner as i32).clamp(0, 255) as u8;
                }
            }
        }
    }
}

fn avg3(a: u8, b: u8, c: u8) -> u8 {
    ((a as u32 + 2 * b as u32 + c as u32 + 2) >> 2) as u8
}
fn avg2(a: u8, b: u8) -> u8 {
    ((a as u32 + b as u32 + 1) >> 1) as u8
}

pub(crate) fn predict4(mode: u8, a: &[u8; 8], l: &[u8; 4], p: u8) -> [[u8; 4]; 4] {
    let mut b = [[0u8; 4]; 4];
    // E: L3 L2 L1 L0 P A0 A1 A2 A3
    let e = [l[3], l[2], l[1], l[0], p, a[0], a[1], a[2], a[3]];
    match mode {
        B_DC => {
            let s: u32 = a[..4].iter().chain(l.iter()).map(|&v| v as u32).sum();
            let v = ((s + 4) >> 3) as u8;
            b = [[v; 4]; 4];
        }
        B_TM => {
            for (row, left) in b.iter_mut().zip(l) {
                *row = [0, 1, 2, 3].map(|c| (i32::from(*left) + i32::from(a[c]) - i32::from(p)).clamp(0, 255) as u8);
            }
        }
        B_VE => {
            let ap = [p, a[0], a[1], a[2], a[3], a[4]];
            b = [[0, 1, 2, 3].map(|c| avg3(ap[c], ap[c + 1], ap[c + 2])); 4];
        }
        B_HE => {
            let rows = [avg3(p, l[0], l[1]), avg3(l[0], l[1], l[2]), avg3(l[1], l[2], l[3]), avg3(l[2], l[3], l[3])];
            for (row, v) in b.iter_mut().zip(rows) {
                *row = [v; 4];
            }
        }
        B_LD => {
            for r in 0..4 {
                for c in 0..4 {
                    b[r][c] = if r + c == 6 { avg3(a[6], a[7], a[7]) } else { avg3(a[r + c], a[r + c + 1], a[r + c + 2]) };
                }
            }
        }
        B_RD => {
            for r in 0..4 {
                for c in 0..4 {
                    b[r][c] = avg3(e[3 - r + c], e[4 - r + c], e[5 - r + c]);
                }
            }
        }
        B_VR => {
            b[3][0] = avg3(e[1], e[2], e[3]);
            b[2][0] = avg3(e[2], e[3], e[4]);
            b[3][1] = avg3(e[3], e[4], e[5]);
            b[1][0] = b[3][1];
            b[2][1] = avg2(e[4], e[5]);
            b[0][0] = b[2][1];
            b[3][2] = avg3(e[4], e[5], e[6]);
            b[1][1] = b[3][2];
            b[2][2] = avg2(e[5], e[6]);
            b[0][1] = b[2][2];
            b[3][3] = avg3(e[5], e[6], e[7]);
            b[1][2] = b[3][3];
            b[2][3] = avg2(e[6], e[7]);
            b[0][2] = b[2][3];
            b[1][3] = avg3(e[6], e[7], e[8]);
            b[0][3] = avg2(e[7], e[8]);
        }
        B_VL => {
            b[0][0] = avg2(a[0], a[1]);
            b[1][0] = avg3(a[0], a[1], a[2]);
            b[2][0] = avg2(a[1], a[2]);
            b[0][1] = b[2][0];
            b[1][1] = avg3(a[1], a[2], a[3]);
            b[3][0] = b[1][1];
            b[2][1] = avg2(a[2], a[3]);
            b[0][2] = b[2][1];
            b[3][1] = avg3(a[2], a[3], a[4]);
            b[1][2] = b[3][1];
            b[2][2] = avg2(a[3], a[4]);
            b[0][3] = b[2][2];
            b[3][2] = avg3(a[3], a[4], a[5]);
            b[1][3] = b[3][2];
            b[2][3] = avg3(a[4], a[5], a[6]);
            b[3][3] = avg3(a[5], a[6], a[7]);
        }
        B_HD => {
            b[3][0] = avg2(e[0], e[1]);
            b[3][1] = avg3(e[0], e[1], e[2]);
            b[2][0] = avg2(e[1], e[2]);
            b[3][2] = b[2][0];
            b[2][1] = avg3(e[1], e[2], e[3]);
            b[3][3] = b[2][1];
            b[2][2] = avg2(e[2], e[3]);
            b[1][0] = b[2][2];
            b[2][3] = avg3(e[2], e[3], e[4]);
            b[1][1] = b[2][3];
            b[1][2] = avg2(e[3], e[4]);
            b[0][0] = b[1][2];
            b[1][3] = avg3(e[3], e[4], e[5]);
            b[0][1] = b[1][3];
            b[0][2] = avg3(e[4], e[5], e[6]);
            b[0][3] = avg3(e[5], e[6], e[7]);
        }
        _ => {
            b[0][0] = avg2(l[0], l[1]);
            b[0][1] = avg3(l[0], l[1], l[2]);
            b[0][2] = avg2(l[1], l[2]);
            b[1][0] = b[0][2];
            b[0][3] = avg3(l[1], l[2], l[3]);
            b[1][1] = b[0][3];
            b[1][2] = avg2(l[2], l[3]);
            b[2][0] = b[1][2];
            b[1][3] = avg3(l[2], l[3], l[3]);
            b[2][1] = b[1][3];
            b[2][2] = l[3];
            b[2][3] = l[3];
            b[3] = [l[3]; 4];
        }
    }
    b
}
