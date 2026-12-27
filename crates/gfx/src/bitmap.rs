//! Glifos en PNG (`CBDT`, `sbix`): decodificado y escalado a la caja que les toca.

use sillar_image::{Format, Limits};
use sillar_text::font::bitmap::BitmapGlyph;

/// Los pixeles de un glifo, en BGRA premultiplicado, a su tamano.
pub(crate) fn decode(glyph: &BitmapGlyph<'_>) -> Option<Vec<u8>> {
    if sillar_image::detect(glyph.png) != Some(Format::Png) {
        return None;
    }
    let pixels = u64::from(glyph.width) * u64::from(glyph.height);
    let limits = Limits { max_pixels: pixels, max_bytes: pixels * 4, max_dimension: glyph.width.max(glyph.height) };
    let image = sillar_image::decode(glyph.png, &limits).ok()?;
    if !image.complete || (image.width, image.height) != (glyph.width, glyph.height) {
        return None;
    }
    let mut pixels = image.rgba;
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    Some(pixels)
}

/// Lo que aporta a cada pixel de destino cada uno de origen, en un eje: (primero, pesos).
///
/// El pixel de destino `i` cubre el tramo de origen que empieza en `(first + i - origin) / scale`. Los pesos suman la
/// parte de ese tramo que cae dentro de la imagen, que suaviza el borde; al reducir se promedia todo lo que cubre y
/// al ampliar se interpola entre los dos pixeles mas cercanos a su centro, sin salir de la imagen.
fn weights(len: u32, first: i32, count: u32, origin: f32, scale: f32) -> Vec<(usize, Vec<f32>)> {
    let (step, end) = (1.0 / scale, len as f32);
    (0..count)
        .map(|i| {
            let from = ((first as f32 + i as f32) - origin) * step;
            if scale < 1.0 {
                let (lo, hi) = (from.floor().max(0.0), (from + step).ceil().min(end));
                let mut at = Vec::new();
                let mut j = lo;
                while j < hi {
                    at.push((((from + step).min(j + 1.0) - from.max(j)) / step).max(0.0));
                    j += 1.0;
                }
                return (lo as usize, at);
            }
            let covered = (((from + step).min(end) - from.max(0.0)) / step).clamp(0.0, 1.0);
            let centre = (from + step / 2.0 - 0.5).clamp(0.0, end - 1.0);
            let (lo, part) = (centre.floor(), centre - centre.floor());
            let mut at = vec![(1.0 - part) * covered];
            if lo + 1.0 < end {
                at.push(part * covered);
            }
            (lo as usize, at)
        })
        .collect()
}

/// Escala `src` (`sw` x `sh`, premultiplicada) a la caja `(x, y, ancho, alto)`, en pixeles respecto al origen del
/// glifo. Devuelve el mapa que la cubre: (izquierda, arriba, ancho, alto, pixeles), o `None` si no hay caja o pasa
/// de `max` de lado.
pub(crate) fn scale(src: &[u8], sw: u32, sh: u32, rect: (f32, f32, f32, f32), max: u32) -> Option<(i32, i32, u32, u32, Vec<u8>)> {
    let (x, y, w, h) = rect;
    if !(w > 0.0 && h > 0.0 && w <= max as f32 && h <= max as f32 && x.abs() < 1e6 && y.abs() < 1e6) || src.len() != sw as usize * sh as usize * 4 {
        return None;
    }
    let (left, top) = (x.floor(), y.floor());
    let (dw, dh) = (((x + w).ceil() - left) as u32, ((y + h).ceil() - top) as u32);
    if dw == 0 || dh == 0 || dw > max || dh > max {
        return None;
    }
    let across = weights(sw, left as i32, dw, x, w / sw as f32);
    let down = weights(sh, top as i32, dh, y, h / sh as f32);
    // Primero a lo ancho, fila a fila, y despues a lo alto.
    let (sw, dw_) = (sw as usize, dw as usize);
    let mut wide = vec![0.0f32; dw_ * sh as usize * 4];
    for (row, out) in src.chunks_exact(sw * 4).zip(wide.chunks_exact_mut(dw_ * 4)) {
        for ((first, at), o) in across.iter().zip(out.as_chunks_mut::<4>().0) {
            for (k, &weight) in at.iter().enumerate() {
                let p = &row[(first + k) * 4..(first + k) * 4 + 4];
                for c in 0..4 {
                    o[c] += f32::from(p[c]) * weight;
                }
            }
        }
    }
    let mut data = vec![0u8; dw_ * dh as usize * 4];
    let mut sum = vec![0.0f32; dw_ * 4];
    for ((first, at), out) in down.iter().zip(data.chunks_exact_mut(dw_ * 4)) {
        sum.fill(0.0);
        for (k, &weight) in at.iter().enumerate() {
            let row = &wide[(first + k) * dw_ * 4..(first + k + 1) * dw_ * 4];
            sum.iter_mut().zip(row).for_each(|(s, v)| *s += v * weight);
        }
        out.iter_mut().zip(&sum).for_each(|(o, s)| *o = (s + 0.5).clamp(0.0, 255.0) as u8);
    }
    Some((left as i32, top as i32, dw, dh, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, colour: [u8; 4]) -> Vec<u8> {
        (0..w * h).flat_map(|_| colour).collect()
    }

    #[test]
    fn scaling_keeps_the_colour_and_the_coverage() {
        let colour = [40, 80, 200, 255];
        for (w, h, rect) in [(8, 8, (0.0, 0.0, 4.0, 4.0)), (136, 128, (0.0, -15.0, 20.0, 19.0)), (4, 4, (0.0, 0.0, 12.0, 12.0))] {
            let (left, top, dw, dh, data) = scale(&solid(w, h, colour), w, h, rect, 512).unwrap();
            assert_eq!((left, top), (rect.0 as i32, rect.1 as i32));
            assert_eq!(data.len(), (dw * dh * 4) as usize);
            let middle = ((dh / 2 * dw + dw / 2) * 4) as usize;
            assert_eq!(data[middle..middle + 4], colour);
            // Lo cubierto es el area de la caja.
            let covered: f32 = data.as_chunks::<4>().0.iter().map(|p| f32::from(p[3]) / 255.0).sum();
            assert!((covered - rect.2 * rect.3).abs() / (rect.2 * rect.3) < 0.02, "{covered} {rect:?}");
        }
        // Medio pixel de desplazamiento se reparte entre dos.
        let (left, _, dw, _, data) = scale(&solid(2, 2, colour), 2, 2, (0.5, 0.0, 1.0, 1.0), 512).unwrap();
        assert_eq!((left, dw), (0, 2));
        assert_eq!((data[3], data[7]), (128, 128));
    }

    #[test]
    fn a_box_out_of_bounds_gives_nothing() {
        let src = solid(4, 4, [1, 2, 3, 4]);
        for rect in [(0.0, 0.0, 600.0, 4.0), (0.0, 0.0, 0.0, 4.0), (0.0, 0.0, f32::NAN, 4.0), (f32::INFINITY, 0.0, 4.0, 4.0), (0.5, 0.0, 512.0, 4.0)] {
            assert!(scale(&src, 4, 4, rect, 512).is_none(), "{rect:?}");
        }
        assert!(scale(&src, 8, 4, (0.0, 0.0, 4.0, 4.0), 512).is_none());
    }
}
