//! Codificador PNG (8 bits, RGB o RGBA segun haya transparencia) para capturas.

use crate::Error;
use sillar_codec::{adler32, crc32, deflate};

/// Disposicion del alfa en el buffer de entrada del codificador.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// RGBA con alfa recto.
    Straight,
    /// RGBA con alfa premultiplicado (se desmultiplica al codificar).
    Premultiplied,
}

fn chunk(out: &mut Vec<u8>, ty: &[u8; 4], body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(ty);
    out.extend_from_slice(body);
    let c = crc32(&out[start..]);
    out.extend_from_slice(&c.to_be_bytes());
}

/// Deja en `out` cada byte de la fila menos lo que `predict` saca de sus vecinos: el de la
/// izquierda, el de arriba y el de arriba a la izquierda. Un bucle por filtro, sin decisiones
/// dentro, para que el compilador lo haga de muchos en muchos bytes.
#[inline]
fn filtered(row: &[u8], prev: &[u8], bpp: usize, out: &mut [u8], predict: impl Fn(u8, u8, u8) -> u8) {
    // El primer pixel no tiene a nadie a la izquierda.
    let first = bpp.min(row.len());
    for ((o, &x), &b) in out[..first].iter_mut().zip(row).zip(prev) {
        *o = x.wrapping_sub(predict(0, b, 0));
    }
    let left = &row[..row.len() - first];
    let corner = &prev[..row.len() - first];
    for ((((o, &x), &a), &b), &c) in out[first..].iter_mut().zip(&row[first..]).zip(left).zip(&prev[first..]).zip(corner) {
        *o = x.wrapping_sub(predict(a, b, c));
    }
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (i16::from(a), i16::from(b), i16::from(c));
    let (pa, pb, pc) = ((ib - ic).abs(), (ia - ic).abs(), (ia + ib - 2 * ic).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// El filtro `f` (0 a 4) de una fila; `prev` es la de encima.
fn filter_row(f: u8, row: &[u8], prev: &[u8], bpp: usize, out: &mut [u8]) {
    match f {
        0 => out.copy_from_slice(row),
        1 => filtered(row, prev, bpp, out, |a, _, _| a),
        2 => filtered(row, prev, bpp, out, |_, b, _| b),
        // La media redondeada hacia abajo sin salir de un byte.
        3 => filtered(row, prev, bpp, out, |a, b, _| (a & b) + ((a ^ b) >> 1)),
        _ => filtered(row, prev, bpp, out, paeth),
    }
}

/// Suma de los valores absolutos, con signo, de una fila filtrada: con ella se elige filtro.
fn cost(row: &[u8]) -> u64 {
    row.chunks(4096).map(|part| u64::from(part.iter().map(|&b| u32::from(b.min(b.wrapping_neg()))).sum::<u32>())).sum()
}

/// Deja en `cur` los pixeles de la fila `src` (RGBA) tal como van al PNG: `bpp` bytes por
/// pixel y el alfa recto.
fn png_row(src: &[u8], format: PixelFormat, bpp: usize, cur: &mut [u8]) {
    if bpp == 3 {
        // Sin canal alfa son todos opacos: no hay nada que desmultiplicar.
        for (p, q) in src.as_chunks::<4>().0.iter().zip(cur.as_chunks_mut::<3>().0) {
            *q = [p[0], p[1], p[2]];
        }
        return;
    }
    cur.copy_from_slice(src);
    if format == PixelFormat::Premultiplied {
        for p in cur.as_chunks_mut::<4>().0 {
            let a = u32::from(p[3]);
            if a != 255 && a != 0 {
                for c in &mut p[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
    }
}

/// Las filas filtradas, cada una con el filtro que menos suma delante (el primero si empatan).
fn filtered_rows(width: usize, height: usize, rgba: &[u8], format: PixelFormat, bpp: usize) -> Vec<u8> {
    let rb = width * bpp;
    let mut raw = Vec::with_capacity((rb + 1) * height);
    let (mut prev, mut cur) = (vec![0u8; rb], vec![0u8; rb]);
    let (mut best_row, mut cand) = (vec![0u8; rb], vec![0u8; rb]);
    for src in rgba.chunks_exact(width * 4).take(height) {
        png_row(src, format, bpp, &mut cur);
        let (mut best, mut best_cost) = (0u8, u64::MAX);
        for f in 0..5u8 {
            filter_row(f, &cur, &prev, bpp, &mut cand);
            let c = cost(&cand);
            if c < best_cost {
                best_cost = c;
                best = f;
                std::mem::swap(&mut best_row, &mut cand);
            }
        }
        raw.push(best);
        raw.extend_from_slice(&best_row);
        std::mem::swap(&mut prev, &mut cur);
    }
    raw
}

/// Las filas sin filtrar (filtro 0).
fn plain_rows(width: usize, height: usize, rgba: &[u8], format: PixelFormat, bpp: usize) -> Vec<u8> {
    let rb = width * bpp;
    let mut raw = vec![0u8; (rb + 1) * height];
    for (src, row) in rgba.chunks_exact(width * 4).zip(raw.chunks_exact_mut(rb + 1)) {
        png_row(src, format, bpp, &mut row[1..]);
    }
    raw
}

/// Un dibujo plano (texto, una interfaz, un grafico): mas de tres de cada cuatro pixeles son
/// iguales al de su izquierda.
fn flat(rgba: &[u8]) -> bool {
    let pixels = rgba.as_chunks::<4>().0;
    let same = pixels.iter().zip(pixels.iter().skip(1)).filter(|(a, b)| a == b).count();
    same > pixels.len() / 4 * 3
}

/// Filas de cada una de las cuatro tiras con que se prueban los filtros de un dibujo plano.
const STRIP: usize = 16;

/// Si un dibujo plano comprime bastante mejor sin filtrar, visto en cuatro tiras. Suele pasar,
/// sobre todo si tiene pixeles sueltos cambiados (como los que lee un lienzo): filtrar los
/// extiende a sus vecinos y rompe las repeticiones. Un degradado limpio va mejor filtrado.
fn plain_is_smaller(width: usize, height: usize, rgba: &[u8], format: PixelFormat, bpp: usize) -> bool {
    let rows = STRIP.min(height);
    let (mut plain, mut adaptive) = (0, 0);
    for k in 0..4 {
        let at = (height - rows) * k / 3 * width * 4;
        let strip = &rgba[at..at + rows * width * 4];
        plain += deflate::compress_level(&plain_rows(width, rows, strip, format, bpp), 1).len();
        adaptive += deflate::compress_level(&filtered_rows(width, rows, strip, format, bpp), 1).len();
    }
    // Ha de ganar con holgura (un decimo): la prueba es corta y el filtrado, lo corriente.
    plain * 10 < adaptive * 9
}

/// Las filas que van a DEFLATE y el nivel con que comprimirlas. En las fotos y degradados,
/// filtradas y por el camino rapido, que ahorra casi todo el tiempo. Los dibujos planos quedaban
/// bastante mayores con el: sin filtrar comprimen deprisa con el nivel 4, y filtrados van con el 2,
/// que ocupa poco mas que el 4 y tarda menos de la mitad.
fn scanlines(width: usize, height: usize, rgba: &[u8], format: PixelFormat, bpp: usize) -> (Vec<u8>, u8) {
    if !flat(rgba) {
        return (filtered_rows(width, height, rgba, format, bpp), 1);
    }
    if plain_is_smaller(width, height, rgba, format, bpp) {
        return (plain_rows(width, height, rgba, format, bpp), 4);
    }
    (filtered_rows(width, height, rgba, format, bpp), 2)
}

/// Codifica `rgba` (`width * height * 4` bytes) como PNG. Si todos los pixeles son opacos
/// escribe RGB; si no, RGBA.
pub fn encode_png(width: u32, height: u32, rgba: &[u8], format: PixelFormat) -> Result<Vec<u8>, Error> {
    if width == 0 || height == 0 || width > 0x7fff_ffff || height > 0x7fff_ffff {
        return Err(Error::Corrupt("dimensiones"));
    }
    let need = (width as u64).checked_mul(height as u64).and_then(|n| n.checked_mul(4));
    if need != Some(rgba.len() as u64) {
        return Err(Error::Corrupt("tamano del buffer"));
    }
    let opaque = rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
    let (ct, bpp) = if opaque { (2u8, 3usize) } else { (6u8, 4usize) };
    let (raw, level) = scanlines(width as usize, height as usize, rgba, format, bpp);
    let mut z = vec![0x78, 0x5e];
    z.extend_from_slice(&deflate::compress_level(&raw, level));
    z.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut out = Vec::with_capacity(z.len() + 64);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, ct, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    for part in z.chunks(1 << 20) {
        chunk(&mut out, b"IDAT", part);
    }
    chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los filtros segun la especificacion, byte a byte.
    fn by_the_book(f: u8, row: &[u8], prev: &[u8], bpp: usize) -> Vec<u8> {
        (0..row.len())
            .map(|i| {
                let a = if i >= bpp { row[i - bpp] } else { 0 };
                let b = prev[i];
                let c = if i >= bpp { prev[i - bpp] } else { 0 };
                let p = match f {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                    _ => {
                        let p = i32::from(a) + i32::from(b) - i32::from(c);
                        let (pa, pb, pc) = ((p - i32::from(a)).abs(), (p - i32::from(b)).abs(), (p - i32::from(c)).abs());
                        if pa <= pb && pa <= pc {
                            a
                        } else if pb <= pc {
                            b
                        } else {
                            c
                        }
                    }
                };
                row[i].wrapping_sub(p)
            })
            .collect()
    }

    fn noise(seed: u64, len: usize) -> Vec<u8> {
        let mut x = seed | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                // A ratos bytes de los extremos, que son donde fallan las cuentas en un byte.
                if x & 0x300 == 0 { if x & 1 == 0 { 0 } else { 255 } } else { (x >> 24) as u8 }
            })
            .collect()
    }

    /// Cambia el bit bajo de un canal en uno de cada 32 pixeles, como al leer un lienzo.
    fn scatter(rgba: &mut [u8], seed: u64) {
        let hits = noise(seed, rgba.len() / 4);
        for (p, h) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(hits) {
            if h % 32 == 5 {
                p[usize::from(h / 32 % 3)] ^= 1;
            }
        }
    }

    #[test]
    fn flat_drawings_are_left_unfiltered_when_that_is_smaller_and_photos_take_the_fast_level() {
        let (w, h) = (640, 96);
        let image = |f: &dyn Fn(usize, usize) -> [u8; 3]| -> Vec<u8> {
            (0..w * h)
                .flat_map(|i| {
                    let [r, g, b] = f(i % w, i / w);
                    [r, g, b, 255]
                })
                .collect()
        };
        // Bloques de colores con texto de pega y pixeles sueltos cambiados.
        let mut page = image(&|x, y| if y % 16 < 9 && (x * 7 + y * 3) % 23 < 4 { [20, 20, 20] } else { [250, 250, (x / 200 * 40) as u8] });
        scatter(&mut page, 3);
        // Un degradado limpio de lado: todas las filas iguales, que filtradas son ceros.
        let gradient = image(&|x, _| [(x / 8) as u8, 90, (255 - x / 8) as u8]);
        let mut grain = noise(9, w * h * 4);
        grain.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
        for (name, rgba, level, unfiltered) in [("pagina", page, 4, Some(true)), ("degradado", gradient, 2, Some(false)), ("grano", grain, 1, None)] {
            let (raw, got) = scanlines(w, h, &rgba, PixelFormat::Straight, 3);
            assert_eq!(got, level, "{name}");
            // En el grano manda la regla de la menor suma, fila a fila.
            let plain = raw.chunks_exact(w * 3 + 1).all(|row| row[0] == 0);
            assert!(unfiltered.is_none_or(|u| u == plain), "{name}");
            let png = encode_png(w as u32, h as u32, &rgba, PixelFormat::Straight).unwrap();
            let limits = crate::Limits { max_pixels: 1 << 20, max_bytes: 16 << 20, max_dimension: 1024 };
            assert_eq!(crate::decode(&png, &limits).unwrap().rgba, rgba, "{name}");
        }
        // Con menos filas que una tira y sin pixel a la derecha tambien.
        for (w, h) in [(1, 1), (5, 3), (64, 20)] {
            let rgba = [9, 8, 7, 255].repeat(w * h);
            let png = encode_png(w as u32, h as u32, &rgba, PixelFormat::Straight).unwrap();
            let limits = crate::Limits { max_pixels: 1 << 20, max_bytes: 16 << 20, max_dimension: 1024 };
            assert_eq!(crate::decode(&png, &limits).unwrap().rgba, rgba);
        }
    }

    #[test]
    fn filters_and_their_cost_match_the_specification() {
        for bpp in [3, 4] {
            for pixels in 1..=70 {
                let (row, prev) = (noise(pixels as u64 * 3, pixels * bpp), noise(pixels as u64 * 5, pixels * bpp));
                for f in 0..5 {
                    let mut got = vec![0; row.len()];
                    filter_row(f, &row, &prev, bpp, &mut got);
                    let want = by_the_book(f, &row, &prev, bpp);
                    assert_eq!(got, want, "filtro {f}, {pixels} pixeles de {bpp}");
                    assert_eq!(cost(&got), want.iter().map(|&b| u64::from((b as i8).unsigned_abs())).sum::<u64>());
                }
            }
        }
    }

    #[test]
    fn each_row_takes_the_first_of_the_cheapest_filters() {
        for (seed, format) in [(1, PixelFormat::Straight), (2, PixelFormat::Premultiplied)] {
            for bpp in [3, 4] {
                let (w, h) = (37, 9);
                let mut rgba = noise(seed, w * h * 4);
                // Filas lisas, donde empatan varios filtros.
                rgba[w * 4 * 2..w * 4 * 4].fill(if bpp == 3 { 255 } else { 0 });
                if bpp == 3 {
                    rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
                }
                let mut want = Vec::new();
                let mut prev = vec![0; w * bpp];
                for src in rgba.chunks_exact(w * 4) {
                    let row: Vec<u8> = src
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|p| {
                            let a = u32::from(p[3]);
                            let straight = |c: u8| match format {
                                PixelFormat::Premultiplied if a != 0 && a != 255 => ((u32::from(c) * 255 + a / 2) / a).min(255) as u8,
                                _ => c,
                            };
                            [straight(p[0]), straight(p[1]), straight(p[2]), p[3]].into_iter().take(bpp)
                        })
                        .collect();
                    let all: Vec<Vec<u8>> = (0..5).map(|f| by_the_book(f, &row, &prev, bpp)).collect();
                    let sum = |r: &[u8]| r.iter().map(|&b| u64::from((b as i8).unsigned_abs())).sum::<u64>();
                    let best = (0..5).min_by_key(|&f| sum(&all[f])).unwrap_or(0);
                    want.push(best as u8);
                    want.extend_from_slice(&all[best]);
                    prev = row;
                }
                assert_eq!(filtered_rows(w, h, &rgba, format, bpp), want, "{format:?} {bpp}");
            }
        }
    }
}
