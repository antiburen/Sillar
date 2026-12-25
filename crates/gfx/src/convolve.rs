//! `feConvolveMatrix`. Los pixeles pueden ser de los que la pagina no lee: las cuentas son en
//! enteros y se hacen todas, sin ramas ni atajos que dependan de lo que valen.

use crate::geom::{IRect, Rect};

/// Coeficientes de un nucleo como mucho (16 x 16): cada pixel de la superficie los recorre todos.
pub const MAX_KERNEL: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// El borde se repite hacia fuera.
    Duplicate,
    /// Sigue por el lado contrario.
    Wrap,
    /// Fuera es transparente.
    None,
}

impl Edge {
    pub const ALL: [Edge; 3] = [Edge::Duplicate, Edge::Wrap, Edge::None];
}

#[derive(Debug, Clone, PartialEq)]
pub struct Convolution {
    /// Ancho y alto del nucleo.
    pub order: (u16, u16),
    /// Por filas, como se escribe: se aplica girado media vuelta.
    pub kernel: Vec<f32>,
    pub divisor: f32,
    pub bias: f32,
    /// Que columna y fila del nucleo caen sobre el pixel.
    pub target: (u16, u16),
    pub edge: Edge,
    pub preserve_alpha: bool,
}

/// Un coeficiente, ya dividido, con 16 bits de fraccion.
const ONE: f64 = 65536.0;
const LIMIT: f64 = 1.0e6;

impl Convolution {
    /// Si el nucleo se puede aplicar.
    pub fn valid(&self) -> bool {
        let (w, h) = (usize::from(self.order.0), usize::from(self.order.1));
        w > 0 && h > 0 && w * h <= MAX_KERNEL && self.kernel.len() == w * h && self.target.0 < self.order.0 && self.target.1 < self.order.1
    }

    /// Aplica el nucleo a `src`, que cubre `at`; los bordes son los de `area`.
    pub(crate) fn apply(&self, src: &[u8], at: IRect, area: Rect) -> Vec<u8> {
        let (w, h) = (at.w.max(0) as usize, at.h.max(0) as usize);
        let mut out = vec![0u8; w * h * 4];
        // Lo que de `area` cae en la superficie, en sus coordenadas.
        let clamp = |v: f32, low: i32, high: i32| (v.clamp(low as f32, high as f32)) as i64 - i64::from(low);
        let (left, right) = (clamp(area.x, at.x, at.right()), clamp(area.right(), at.x, at.right()));
        let (top, bottom) = (clamp(area.y, at.y, at.bottom()), clamp(area.bottom(), at.y, at.bottom()));
        if !self.valid() || left >= right || top >= bottom {
            return out;
        }
        let scale = |v: f32| {
            let v = f64::from(v) / f64::from(self.divisor);
            if v.is_finite() { (v.clamp(-LIMIT, LIMIT) * ONE).round() as i64 } else { 0 }
        };
        let kernel: Vec<i64> = self.kernel.iter().rev().map(|v| scale(*v)).collect();
        let bias = if self.bias.is_finite() { (f64::from(self.bias).clamp(-LIMIT, LIMIT) * 255.0 * ONE).round() as i64 } else { 0 };
        // Los colores sin premultiplicar, si el alfa se conserva.
        let plain;
        let from: &[u8] = if self.preserve_alpha {
            let mut p = src.to_vec();
            for px in p.as_chunks_mut::<4>().0 {
                let a = px[3];
                for c in &mut px[..3] {
                    *c = crate::filter::straight(*c, a) as u8;
                }
            }
            plain = p;
            &plain
        } else {
            src
        };
        let (kw, kh) = (i64::from(self.order.0), i64::from(self.order.1));
        let (tx, ty) = (i64::from(self.target.0), i64::from(self.target.1));
        // De que columna o fila sale cada una; `None`, de fuera. `duplicate` y `wrap` se quedan en
        // la subregion; `none` lee lo que haya, como Chrome, y es transparente fuera de la entrada.
        let resolve = |v: i64, low: i64, high: i64, whole: usize| match self.edge {
            Edge::Duplicate => Some(v.clamp(low, high - 1) as usize),
            Edge::Wrap => Some((low + (v - low).rem_euclid(high - low)) as usize),
            Edge::None => (v >= 0 && v < whole as i64).then_some(v as usize),
        };
        let columns: Vec<Option<usize>> = (left - tx..right - tx + kw - 1).map(|x| resolve(x, left, right, w)).collect();
        let pixels = from.as_chunks::<4>().0;
        for y in top..bottom {
            let rows: Vec<Option<usize>> = (0..kh).map(|i| resolve(y - ty + i, top, bottom, h)).collect();
            for x in left..right {
                let mut sum = [0i64; 4];
                let taps = &columns[(x - left) as usize..(x - left + kw) as usize];
                for (row, weights) in rows.iter().zip(kernel.chunks_exact(kw as usize)) {
                    let Some(row) = row else { continue };
                    for (column, k) in taps.iter().zip(weights) {
                        let Some(column) = column else { continue };
                        let p = pixels[row * w + column];
                        for c in 0..4 {
                            sum[c] += i64::from(p[c]) * k;
                        }
                    }
                }
                let value = |c: usize| ((sum[c] + bias + 32768) >> 16).clamp(0, 255) as u32;
                let i = y as usize * w + x as usize;
                let (a, keeps) = if self.preserve_alpha { (u32::from(src[i * 4 + 3]), true) } else { (value(3), false) };
                let channel = |c: usize| if keeps { ((value(c) * a + 127) / 255) as u8 } else { value(c).min(a) as u8 };
                out[i * 4..i * 4 + 4].copy_from_slice(&[channel(0), channel(1), channel(2), a as u8]);
            }
        }
        out
    }
}
