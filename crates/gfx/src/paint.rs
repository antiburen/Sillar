//! Sombreado por filas: color solido, gradientes (lineal, radial de dos circulos, conico)
//! e imagenes (vecino, bilineal y mipmaps).

use crate::geom::{Color, Transform};
use crate::list::{Gradient, GradientKind, Image, ImageQuality, Spread};
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;
use std::sync::Arc;

/// Pintura preparada en espacio de dispositivo.
#[derive(Clone)]
pub enum PPaint {
    Solid(u32),
    Gradient(Arc<PGradient>),
    Image(Arc<PImage>),
}

pub struct PGradient {
    pub kind: GradientKind,
    pub spread: Spread,
    /// Dispositivo -> espacio del gradiente.
    pub inv: Transform,
    pub lut: [u32; 256],
    /// Algun color no opaco.
    pub translucent: bool,
}

pub struct PImage {
    pub image: Arc<Image>,
    /// Dispositivo -> pixeles de la imagen (antes de mipmaps).
    pub inv: Transform,
    pub quality: ImageQuality,
    /// Rectangulo fuente en pixeles de imagen (se recorta el muestreo).
    pub src: (f32, f32, f32, f32),
    pub opacity: u32,
    /// Un patron: que ejes se repiten, en x y en y.
    pub wrap: Option<(bool, bool)>,
}

#[inline]
pub fn premul_f(c: Color) -> [f32; 4] {
    let a = c.a as f32 / 255.0;
    [c.b as f32 / 255.0 * a, c.g as f32 / 255.0 * a, c.r as f32 / 255.0 * a, a]
}

#[inline]
pub fn pack(c: [f32; 4]) -> u32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let a = q(c[3]);
    q(c[0]).min(a) | (q(c[1]).min(a) << 8) | (q(c[2]).min(a) << 16) | (a << 24)
}

/// Tabla de 256 colores premultiplicados, interpolados en espacio premultiplicado o, si no,
/// sin premultiplicar y con el alfa aparte.
pub fn gradient_lut(stops: &[(f32, Color)], premultiplied: bool) -> ([u32; 256], bool) {
    let mut lut = [0u32; 256];
    let straight = |c: Color| [c.b, c.g, c.r, c.a].map(|v| f32::from(v) / 255.0);
    let color = |c: Color| if premultiplied { premul_f(c) } else { straight(c) };
    let mut st: Vec<(f32, [f32; 4])> = stops.iter().filter(|s| s.0.is_finite()).map(|s| (s.0, color(s.1))).collect();
    if st.is_empty() {
        return (lut, true);
    }
    // Posiciones monotonas (CSS: una parada menor que la anterior toma su valor).
    let mut maxp = f32::MIN;
    for s in &mut st {
        if s.0 < maxp {
            s.0 = maxp;
        }
        maxp = s.0;
    }
    let translucent = stops.iter().any(|s| s.1.a < 255);
    for (i, l) in lut.iter_mut().enumerate() {
        let t = i as f32 / 255.0;
        let c = if t <= st[0].0 {
            st[0].1
        } else if t >= st[st.len() - 1].0 {
            st[st.len() - 1].1
        } else {
            let mut c = st[st.len() - 1].1;
            for w in st.windows(2) {
                if t >= w[0].0 && t <= w[1].0 {
                    let span = w[1].0 - w[0].0;
                    let f = if span > 0.0 { (t - w[0].0) / span } else { 1.0 };
                    c = [0, 1, 2, 3].map(|k| w[0].1[k] + (w[1].1[k] - w[0].1[k]) * f);
                    break;
                }
            }
            c
        };
        *l = pack(if premultiplied { c } else { [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]] });
    }
    (lut, translucent)
}

impl PGradient {
    pub fn new(g: &Gradient, ctm: &Transform) -> Option<PGradient> {
        let full = ctm.pre(&g.transform);
        let inv = full.invert()?;
        // Normaliza conicos a un intervalo no vacio.
        let mut kind = g.kind;
        if let GradientKind::Conic { center, start_angle, end_angle } = kind
            && (end_angle - start_angle).abs() < 1e-3
        {
            kind = GradientKind::Conic { center, start_angle, end_angle: start_angle + 360.0 };
        }
        let (lut, translucent) = gradient_lut(&g.stops, g.premultiplied);
        Some(PGradient { kind, spread: g.spread, inv, lut, translucent })
    }

    #[inline]
    fn spread_t(&self, t: f32) -> Option<f32> {
        if !t.is_finite() {
            return None;
        }
        Some(match self.spread {
            Spread::Pad => t.clamp(0.0, 1.0),
            Spread::Repeat => t - t.floor(),
            Spread::Reflect => {
                let m = t.rem_euclid(2.0);
                if m > 1.0 { 2.0 - m } else { m }
            }
        })
    }

    /// Rellena `out` con los colores de la fila `y` desde `x`.
    pub fn shade(&self, x: i32, y: i32, out: &mut [u32]) {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        let (mut gx, mut gy) = self.inv.apply_xy(px, py);
        let (dx, dy) = (self.inv.a, self.inv.b);
        match self.kind {
            GradientKind::Linear { start, end } => {
                let (vx, vy) = (end.x - start.x, end.y - start.y);
                let l2 = vx * vx + vy * vy;
                if l2 <= 1e-12 {
                    let c = self.lut[255];
                    out.iter_mut().for_each(|o| *o = c);
                    return;
                }
                let mut t = ((gx - start.x) * vx + (gy - start.y) * vy) / l2;
                let dt = (dx * vx + dy * vy) / l2;
                if self.spread == Spread::Pad {
                    for o in out.iter_mut() {
                        let i = (t.clamp(0.0, 1.0) * 255.0 + 0.5) as usize;
                        *o = self.lut[i.min(255)];
                        t += dt;
                    }
                } else {
                    for o in out.iter_mut() {
                        *o = self.spread_t(t).map(|t| self.lut[(t * 255.0 + 0.5) as usize & 255]).unwrap_or(0);
                        t += dt;
                    }
                }
            }
            GradientKind::Radial { c0, r0, c1, r1 } => {
                let cdx = c1.x - c0.x;
                let cdy = c1.y - c0.y;
                let dr = r1 - r0;
                let a = cdx * cdx + cdy * cdy - dr * dr;
                let simple = cdx == 0.0 && cdy == 0.0 && r0 == 0.0 && r1 > 0.0;
                for o in out.iter_mut() {
                    let pdx = gx - c0.x;
                    let pdy = gy - c0.y;
                    let t = if simple {
                        Some((pdx * pdx + pdy * pdy).sqrt() / r1)
                    } else {
                        let b = pdx * cdx + pdy * cdy + r0 * dr;
                        let c = pdx * pdx + pdy * pdy - r0 * r0;
                        if a.abs() < 1e-6 {
                            if b.abs() < 1e-9 {
                                None
                            } else {
                                let t = c / (2.0 * b);
                                if r0 + t * dr >= 0.0 { Some(t) } else { None }
                            }
                        } else {
                            let disc = b * b - a * c;
                            if disc < 0.0 {
                                None
                            } else {
                                let s = disc.sqrt();
                                let t1 = (b + s) / a;
                                let t2 = (b - s) / a;
                                let (hi, lo) = if t1 > t2 { (t1, t2) } else { (t2, t1) };
                                if r0 + hi * dr >= 0.0 {
                                    Some(hi)
                                } else if r0 + lo * dr >= 0.0 {
                                    Some(lo)
                                } else {
                                    None
                                }
                            }
                        }
                    };
                    *o = t.and_then(|t| self.spread_t(t)).map(|t| self.lut[(t * 255.0 + 0.5) as usize & 255]).unwrap_or(0);
                    gx += dx;
                    gy += dy;
                }
            }
            GradientKind::Conic { center, start_angle, end_angle } => {
                let span = end_angle - start_angle;
                for o in out.iter_mut() {
                    // 0 grados arriba, sentido horario (y hacia abajo).
                    let ang = (gx - center.x).atan2(-(gy - center.y)).to_degrees();
                    let rel = (ang - start_angle).rem_euclid(360.0);
                    let t = rel / span;
                    *o = self.spread_t(t).map(|t| self.lut[(t * 255.0 + 0.5) as usize & 255]).unwrap_or(0);
                    gx += dx;
                    gy += dy;
                }
            }
        }
    }
}

/// Niveles de mipmap (cada uno la mitad) generados bajo demanda.
fn mips(img: &Image) -> &Vec<(u32, u32, Vec<u8>)> {
    img.mips.get_or_init(|| {
        let mut v: Vec<(u32, u32, Vec<u8>)> = Vec::new();
        let (mut w, mut h) = (img.width, img.height);
        let mut src: Vec<u8> = img.data.to_vec();
        while w > 1 || h > 1 {
            let nw = (w / 2).max(1);
            let nh = (h / 2).max(1);
            let mut d = vec![0u8; (nw * nh * 4) as usize];
            for y in 0..nh {
                for x in 0..nw {
                    let mut acc = [0u32; 4];
                    for (sx, sy) in [(2 * x, 2 * y), (2 * x + 1, 2 * y), (2 * x, 2 * y + 1), (2 * x + 1, 2 * y + 1)] {
                        let sx = sx.min(w - 1);
                        let sy = sy.min(h - 1);
                        let o = ((sy * w + sx) * 4) as usize;
                        for k in 0..4 {
                            acc[k] += src[o + k] as u32;
                        }
                    }
                    let o = ((y * nw + x) * 4) as usize;
                    for k in 0..4 {
                        d[o + k] = ((acc[k] + 2) / 4) as u8;
                    }
                }
            }
            v.push((nw, nh, d.clone()));
            src = d;
            w = nw;
            h = nh;
            if v.len() > 16 {
                break;
            }
        }
        v
    })
}

#[inline]
fn fetch(data: &[u8], w: u32, h: u32, x: i32, y: i32) -> [u32; 4] {
    let x = x.clamp(0, w as i32 - 1) as usize;
    let y = y.clamp(0, h as i32 - 1) as usize;
    let o = (y * w as usize + x) * 4;
    match data.get(o..o + 4) {
        Some(p) => [p[0] as u32, p[1] as u32, p[2] as u32, p[3] as u32],
        None => [0; 4],
    }
}

/// Fila de una imagen sin giro, con la misma interpolacion bilineal que el caso general.
/// `at` es (u inicial, paso, v) en pixeles de la imagen sin reducir.
/// `within` son el primer y el ultimo pixel que se pueden leer en cada eje.
#[allow(clippy::too_many_arguments)]
fn upright_row(data: &[u8], (w, h): (u32, u32), within: ((i32, i32), (i32, i32)), at: (f32, f32, f32), f: f32, (sl, sr): (f32, f32), op: u32, out: &mut [u32]) {
    let ((mut u, du, v), wide) = (at, w as usize * 4);
    let (across, down) = within;
    let row = |y: i64| data.get(y.clamp(down.0.into(), down.1.into()).min(i64::from(h) - 1) as usize * wide..).and_then(|d| d.get(..wide));
    let fixed = |x: f32| (f64::from(x) * 65536.0).floor() as i64;
    let fv = fixed(v * f - 0.5);
    let (Some(top), Some(bottom)) = (row(fv >> 16), row((fv >> 16) + 1)) else { return out.fill(0) };
    let ay = ((fv >> 8) & 255) as u32;
    let start = fixed(u * f - 0.5);
    let step = (f64::from(du * f) * 65536.0).round() as i64;
    let n = out.len();
    // Escala 1 y posicion entera (lo normal en video): se copia.
    if step == 65536 && start & 0xFF00 == 0 && ay == 0 && op == 255 && start >= 0 && u >= sl && u + (n as f32 - 1.0) < sr {
        let x = (start >> 16) as usize * 4;
        if let Some(src) = top.get(x..x + n * 4) {
            for (o, p) in out.iter_mut().zip(src.as_chunks::<4>().0) {
                *o = u32::from_le_bytes(*p);
            }
            return;
        }
    }
    let pixel = |r: &[u8], x: i64| {
        let o = x.clamp(across.0.into(), across.1.into()) as usize * 4;
        r.get(o..o + 4).map_or(0, |p| u32::from_le_bytes([p[0], p[1], p[2], p[3]]))
    };
    #[cfg(target_arch = "x86_64")]
    if let Some(cpu) = sillar_arch::simd::Ssse3::detect() {
        let row = Upright { top, bottom, across, start, step, u, du, sl, sr, ay, op };
        return upright_simd(cpu, &row, out);
    }
    // Dos canales por palabra: cada producto cabe en 16 bits.
    let mix = |a: u32, b: u32, t: u32| {
        let even = (a & 0x00FF_00FF) * (256 - t) + (b & 0x00FF_00FF) * t;
        let odd = ((a >> 8) & 0x00FF_00FF) * (256 - t) + ((b >> 8) & 0x00FF_00FF) * t;
        (even, odd)
    };
    let mut x = start;
    for o in out.iter_mut() {
        *o = if u < sl || u >= sr {
            0
        } else {
            let (x0, ax) = (x >> 16, ((x >> 8) & 255) as u32);
            let (te, to) = mix(pixel(top, x0), pixel(top, x0 + 1), ax);
            let (be, bo) = mix(pixel(bottom, x0), pixel(bottom, x0 + 1), ax);
            let join = |a: u32, b: u32, shift: u32| (((a >> shift) & 0xFFFF) * (256 - ay) + ((b >> shift) & 0xFFFF) * ay + (1 << 15)) >> 16;
            let px = join(te, be, 0) | (join(to, bo, 0) << 8) | (join(te, be, 16) << 16) | (join(to, bo, 16) << 24);
            if op < 255 { scale_px(px, op) } else { px }
        };
        u += du;
        x += step;
    }
}

/// Lo que `upright_row` sabe de la fila.
#[cfg(target_arch = "x86_64")]
struct Upright<'a> {
    top: &'a [u8],
    bottom: &'a [u8],
    across: (i32, i32),
    start: i64,
    step: i64,
    u: f32,
    du: f32,
    sl: f32,
    sr: f32,
    ay: u32,
    op: u32,
}

/// Los pixeles `x0` y `x0 + 1` de la fila, sin salirse del recorte.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn pair(row: &[u8], x0: i64, across: (i32, i32)) -> i64 {
    if x0 >= i64::from(across.0)
        && x0 < i64::from(across.1)
        && let Some(p) = row.get(x0 as usize * 4..).and_then(|r| r.first_chunk::<8>())
    {
        return i64::from_le_bytes(*p);
    }
    let pixel = |x: i64| {
        let o = x.clamp(across.0.into(), across.1.into()) as usize * 4;
        row.get(o..).and_then(|r| r.first_chunk::<4>()).map_or(0, |p| u32::from_le_bytes(*p))
    };
    (u64::from(pixel(x0)) | u64::from(pixel(x0 + 1)) << 32) as i64
}

// La misma cuenta entera que la via escalar, los cuatro canales a la vez: primero las dos filas
// (como mucho 255 * 256, en 16 bits) y despues las dos columnas, que dan 32.
#[cfg(target_arch = "x86_64")]
sillar_arch::simd_fn! {
    fn upright_simd(Ssse3; row: &Upright<'_>, out: &mut [u32]) {
        let Upright { top, bottom, across, start, step, mut u, du, sl, sr, ay, op } = *row;
        // Cada canal de los dos pixeles, juntos y en 16 bits: B0 B1 G0 G1 R0 R1 A0 A1.
        let spread = _mm_set_epi8(-1, 7, -1, 3, -1, 6, -1, 2, -1, 5, -1, 1, -1, 4, -1, 0);
        let (above, below) = (_mm_set1_epi16((256 - ay) as i16), _mm_set1_epi16(ay as i16));
        // `pmaddwd` multiplica con signo: se le resta 32768 a cada canal y se devuelve despues,
        // que como los dos pesos suman 256 son justo `32768 * 256`.
        let bias = _mm_set1_epi16(i16::MIN);
        let back = _mm_set1_epi32(32768 * 256 + 32768);
        let mut x = start;
        for o in out.iter_mut() {
            *o = if u < sl || u >= sr {
                0
            } else {
                let (x0, ax) = (x >> 16, ((x >> 8) & 255) as u32);
                let t = _mm_shuffle_epi8(_mm_cvtsi64_si128(pair(top, x0, across)), spread);
                let b = _mm_shuffle_epi8(_mm_cvtsi64_si128(pair(bottom, x0, across)), spread);
                let v = _mm_add_epi16(_mm_mullo_epi16(t, above), _mm_mullo_epi16(b, below));
                let weights = _mm_set1_epi32(((ax << 16) | (256 - ax)) as i32);
                let sum = _mm_add_epi32(_mm_madd_epi16(_mm_xor_si128(v, bias), weights), back);
                let words = _mm_packs_epi32(_mm_srli_epi32::<16>(sum), _mm_setzero_si128());
                let px = _mm_cvtsi128_si32(_mm_packus_epi16(words, words)) as u32;
                if op < 255 { scale_px(px, op) } else { px }
            };
            u += du;
            x += step;
        }
    }
}

impl PImage {
    pub fn shade(&self, x: i32, y: i32, out: &mut [u32]) {
        if let Some(wrap) = self.wrap {
            return self.shade_pattern(wrap, x, y, out);
        }
        let img = &*self.image;
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        let (mut u, mut v) = self.inv.apply_xy(px, py);
        let (du, dv) = (self.inv.a, self.inv.b);
        // Factor de reduccion (pixeles de imagen por pixel de dispositivo).
        let sx = (self.inv.a * self.inv.a + self.inv.b * self.inv.b).sqrt();
        let sy = (self.inv.c * self.inv.c + self.inv.d * self.inv.d).sqrt();
        let (sl, st, sr, sb) = self.src;
        // Los niveles reducidos mezclan pixeles vecinos: en un recorte, solo si se reducen los dos ejes.
        let partial = sl > 0.0 || st > 0.0 || sr < img.width as f32 || sb < img.height as f32;
        let scale = if partial { sx.min(sy) } else { sx.max(sy) };
        let (mut data, mut w, mut h, mut f) = (&img.data[..], img.width, img.height, 1.0f32);
        if self.quality == ImageQuality::High && scale > 1.5 {
            let level = (scale.log2().floor() as usize).max(1);
            let m = mips(img);
            // Una imagen de un pixel no tiene niveles.
            if let Some(l) = level.min(m.len()).checked_sub(1).and_then(|i| m.get(i)) {
                data = &l.2;
                w = l.0;
                h = l.1;
                f = w as f32 / img.width as f32;
            }
        }
        // El filtrado no sale del recorte pedido: los pixeles de fuera no se mezclan.
        let within = |a: f32, b: f32, len: u32| {
            let last = (len as i32 - 1).max(0);
            // Al pixel mas cercano: un recorte que se sale menos de medio no toma el vecino.
            let first = ((a * f).round() as i32).clamp(0, last);
            (first, ((b * f).round() as i32 - 1).clamp(first, last))
        };
        let (across, down) = (within(sl, sr, w), within(st, sb, h));
        let op = self.opacity;
        if dv == 0.0 && self.inv.c == 0.0 && self.quality != ImageQuality::Pixelated {
            // Sin giro: toda la fila sale de las mismas dos filas de la imagen.
            if v < st || v >= sb {
                return out.fill(0);
            }
            return upright_row(data, (w, h), (across, down), (u, du, v), f, (sl, sr), op, out);
        }
        for o in out.iter_mut() {
            if u < sl || v < st || u >= sr || v >= sb {
                *o = 0;
            } else {
                let c = match self.quality {
                    ImageQuality::Pixelated => fetch(data, w, h, (u * f) as i32, (v * f) as i32),
                    _ => {
                        let fu = u * f - 0.5;
                        let fv = v * f - 0.5;
                        let x0 = fu.floor();
                        let y0 = fv.floor();
                        let ax = ((fu - x0) * 256.0) as u32;
                        let ay = ((fv - y0) * 256.0) as u32;
                        let (x0, y0) = (x0 as i32, y0 as i32);
                        let (xa, xb) = (x0.clamp(across.0, across.1), x0.saturating_add(1).clamp(across.0, across.1));
                        let (ya, yb) = (y0.clamp(down.0, down.1), y0.saturating_add(1).clamp(down.0, down.1));
                        let p00 = fetch(data, w, h, xa, ya);
                        let p10 = fetch(data, w, h, xb, ya);
                        let p01 = fetch(data, w, h, xa, yb);
                        let p11 = fetch(data, w, h, xb, yb);
                        let mut c = [0u32; 4];
                        for k in 0..4 {
                            let top = p00[k] * (256 - ax) + p10[k] * ax;
                            let bot = p01[k] * (256 - ax) + p11[k] * ax;
                            c[k] = (top * (256 - ay) + bot * ay + (1 << 15)) >> 16;
                        }
                        c
                    }
                };
                let mut px = c[0] | (c[1] << 8) | (c[2] << 16) | (c[3] << 24);
                if op < 255 {
                    px = scale_px(px, op);
                }
                *o = px;
            }
            u += du;
            v += dv;
        }
    }
}

impl PImage {
    /// Muestrea un patron: en los ejes que se repiten los vecinos salen del otro lado de la
    /// imagen (sin costuras entre copias); en los demas, del borde.
    fn shade_pattern(&self, repeat: (bool, bool), x: i32, y: i32, out: &mut [u32]) {
        let img = &*self.image;
        if img.width == 0 || img.height == 0 {
            return out.fill(0);
        }
        let nearest = self.quality == ImageQuality::Pixelated;
        let half = if nearest { 0.0 } else { 0.5 };
        let (u, v) = self.inv.apply_xy(x as f32 + 0.5, y as f32 + 0.5);
        let across = Axis::new(u - half, self.inv.a, img.width, repeat.0);
        let down = Axis::new(v - half, self.inv.b, img.height, repeat.1);
        let row = PatternRow { data: &img.data, wide: img.width as usize * 4, across, down, op: self.opacity };
        if nearest {
            return row.nearest(out);
        }
        #[cfg(target_arch = "x86_64")]
        if let Some(cpu) = sillar_arch::simd::Ssse3::detect() {
            return pattern_simd(cpu, row, out);
        }
        row.bilinear(out);
    }
}

/// Una coordenada de un patron a lo largo de una fila, en 16.16. En los ejes que se repiten se
/// queda siempre dentro de la imagen: no hay divisiones por pixel.
#[derive(Clone, Copy)]
struct Axis {
    at: i64,
    step: i64,
    last: i64,
    /// El tamano del eje si se repite, o 0.
    period: i64,
}

impl Axis {
    /// `len` no es 0.
    fn new(at: f32, step: f32, len: u32, repeat: bool) -> Self {
        let period = if repeat { i64::from(len) << 16 } else { 0 };
        let wrap = |x: i64| if period > 0 { x.rem_euclid(period) } else { x };
        let at = wrap((f64::from(at) * 65536.0).floor() as i64);
        let step = wrap((f64::from(step) * 65536.0).round() as i64);
        Self { at, step, last: i64::from(len) - 1, period }
    }

    /// Los dos pixeles vecinos y el peso del segundo, y avanza.
    #[inline(always)]
    fn next(&mut self) -> (usize, usize, u32) {
        let (i, t) = (self.at >> 16, ((self.at >> 8) & 255) as u32);
        let (first, second) =
            if self.period > 0 { (i, if i >= self.last { 0 } else { i + 1 }) } else { (i.clamp(0, self.last), i.saturating_add(1).clamp(0, self.last)) };
        self.at = self.at.saturating_add(self.step);
        if self.period > 0 && self.at >= self.period {
            self.at -= self.period;
        }
        (first as usize, second as usize, t)
    }
}

/// Una fila de un patron.
struct PatternRow<'a> {
    data: &'a [u8],
    /// Bytes de una fila de la imagen.
    wide: usize,
    across: Axis,
    down: Axis,
    op: u32,
}

#[inline(always)]
fn texel(row: &[u8], x: usize) -> u32 {
    row.get(x * 4..).and_then(|r| r.first_chunk::<4>()).map_or(0, |p| u32::from_le_bytes(*p))
}

/// Los dos vecinos de una fila: seguidos salvo al dar la vuelta o en el borde.
#[inline(always)]
fn texels(row: &[u8], x0: usize, x1: usize) -> u64 {
    if x1 == x0 + 1
        && let Some(p) = row.get(x0 * 4..).and_then(|r| r.first_chunk::<8>())
    {
        return u64::from_le_bytes(*p);
    }
    u64::from(texel(row, x0)) | u64::from(texel(row, x1)) << 32
}

impl<'a> PatternRow<'a> {
    #[inline(always)]
    fn line(data: &'a [u8], wide: usize, y: usize) -> &'a [u8] {
        data.get(y * wide..).and_then(|d| d.get(..wide)).unwrap_or(&[])
    }

    fn nearest(mut self, out: &mut [u32]) {
        for o in out.iter_mut() {
            let ((x, ..), (y, ..)) = (self.across.next(), self.down.next());
            let px = texel(Self::line(self.data, self.wide, y), x);
            *o = if self.op < 255 { scale_px(px, self.op) } else { px };
        }
    }

    fn bilinear(mut self, out: &mut [u32]) {
        // Dos canales por palabra: cada producto cabe en 16 bits.
        let mix = |p: u64, t: u32| {
            let (a, b) = (p as u32, (p >> 32) as u32);
            let even = (a & 0x00FF_00FF) * (256 - t) + (b & 0x00FF_00FF) * t;
            let odd = ((a >> 8) & 0x00FF_00FF) * (256 - t) + ((b >> 8) & 0x00FF_00FF) * t;
            (even, odd)
        };
        for o in out.iter_mut() {
            let ((x0, x1, ax), (y0, y1, ay)) = (self.across.next(), self.down.next());
            let (te, to) = mix(texels(Self::line(self.data, self.wide, y0), x0, x1), ax);
            let (be, bo) = mix(texels(Self::line(self.data, self.wide, y1), x0, x1), ax);
            let join = |a: u32, b: u32, shift: u32| (((a >> shift) & 0xFFFF) * (256 - ay) + ((b >> shift) & 0xFFFF) * ay + (1 << 15)) >> 16;
            let px = join(te, be, 0) | (join(to, bo, 0) << 8) | (join(te, be, 16) << 16) | (join(to, bo, 16) << 24);
            *o = if self.op < 255 { scale_px(px, self.op) } else { px };
        }
    }
}

// La cuenta de `upright_simd`, con las filas y el peso vertical de cada pixel.
#[cfg(target_arch = "x86_64")]
sillar_arch::simd_fn! {
    fn pattern_simd(Ssse3; row: PatternRow<'_>, out: &mut [u32]) {
        let PatternRow { data, wide, mut across, mut down, op } = row;
        let spread = _mm_set_epi8(-1, 7, -1, 3, -1, 6, -1, 2, -1, 5, -1, 1, -1, 4, -1, 0);
        let bias = _mm_set1_epi16(i16::MIN);
        let back = _mm_set1_epi32(32768 * 256 + 32768);
        // Sin giro toda la fila sale de las mismas dos filas de la imagen y con el mismo peso.
        let level = down.step == 0;
        let rows = |(y0, y1, ay): (usize, usize, u32)| {
            let (above, below) = (_mm_set1_epi16((256 - ay) as i16), _mm_set1_epi16(ay as i16));
            (PatternRow::line(data, wide, y0), PatternRow::line(data, wide, y1), above, below)
        };
        let mut held = rows(down.next());
        for (i, o) in out.iter_mut().enumerate() {
            if !level && i > 0 {
                held = rows(down.next());
            }
            let (first, second, above, below) = held;
            let (x0, x1, ax) = across.next();
            let t = _mm_shuffle_epi8(_mm_cvtsi64_si128(texels(first, x0, x1) as i64), spread);
            let b = _mm_shuffle_epi8(_mm_cvtsi64_si128(texels(second, x0, x1) as i64), spread);
            let v = _mm_add_epi16(_mm_mullo_epi16(t, above), _mm_mullo_epi16(b, below));
            let weights = _mm_set1_epi32(((ax << 16) | (256 - ax)) as i32);
            let sum = _mm_add_epi32(_mm_madd_epi16(_mm_xor_si128(v, bias), weights), back);
            let words = _mm_packs_epi32(_mm_srli_epi32::<16>(sum), _mm_setzero_si128());
            let px = _mm_cvtsi128_si32(_mm_packus_epi16(words, words)) as u32;
            *o = if op < 255 { scale_px(px, op) } else { px };
        }
    }
}

/// Multiplica un pixel premultiplicado por `s`/255.
#[inline]
pub fn scale_px(p: u32, s: u32) -> u32 {
    let rb = (p & 0x00FF_00FF) * s + 0x0080_0080;
    let rb = ((rb + ((rb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
    let ag = ((p >> 8) & 0x00FF_00FF) * s + 0x0080_0080;
    let ag = (ag + ((ag >> 8) & 0x00FF_00FF)) & 0xFF00_FF00;
    rb | ag
}

impl PPaint {
    pub fn is_opaque_solid(&self) -> bool {
        matches!(self, PPaint::Solid(c) if c >> 24 == 255)
    }
    pub fn shade(&self, x: i32, y: i32, out: &mut [u32]) {
        match self {
            PPaint::Solid(c) => out.iter_mut().for_each(|o| *o = *c),
            PPaint::Gradient(g) => g.shade(x, y, out),
            PPaint::Image(i) => i.shade(x, y, out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ampliar un trozo de una imagen no mezcla los pixeles de fuera del trozo.
    #[test]
    fn filtering_stays_inside_the_source_rect() {
        // Verde en las dos columnas y filas del medio, rojo alrededor.
        let data: Vec<u8> =
            (0..16u32).flat_map(|i| if (1..3).contains(&(i % 4)) && (1..3).contains(&(i / 4)) { [0, 255, 0, 255] } else { [255, 0, 0, 255] }).collect();
        let image = Image::new(4, 4, data).unwrap();
        for c in [0.0f32, 1e-12] {
            let part = PImage {
                image: image.clone(),
                inv: Transform { a: 0.125, b: 0.0, c, d: 0.125, e: 1.0, f: 1.0 },
                quality: ImageQuality::Low,
                src: (1.0, 1.0, 3.0, 3.0),
                opacity: 255,
                wrap: None,
            };
            for y in 0..16 {
                let mut out = [0u32; 16];
                part.shade(0, y, &mut out);
                assert!(out.iter().all(|p| *p == 0xFF00_FF00), "fila {y}: {out:x?}");
            }
        }
    }

    /// El patron mezcla los vecinos del otro lado de la imagen, con giro o sin el, y las dos
    /// cuentas (con SIMD o sin el) dan lo mismo que la de referencia.
    #[test]
    fn pattern_samples_wrap_around() {
        let data: Vec<u8> = (0..5 * 3 * 4u32).map(|i| if i % 4 == 3 { 255 } else { (i * 37 % 251) as u8 }).collect();
        let image = Image::new(5, 3, data.clone()).unwrap();
        for (a, b, e, f) in [(1.0f32, 0.0f32, 0.5f32, 0.25f32), (0.875, 0.5, -20.0, 7.0), (-0.375, -1.25, 1e3, -1e3), (7.5, 0.0, 0.0, 0.0)] {
            for repeat in [(true, true), (true, false), (false, false)] {
                let paint = PImage {
                    image: image.clone(),
                    inv: Transform { a, b, c: -b, d: a, e, f },
                    quality: ImageQuality::Low,
                    src: (0.0, 0.0, 5.0, 3.0),
                    opacity: 255,
                    wrap: Some(repeat),
                };
                let mut out = [0u32; 64];
                paint.shade(-9, 4, &mut out);
                let (u0, v0) = paint.inv.apply_xy(-8.5, 4.5);
                // La referencia, en coma flotante y con su propia vuelta.
                let near = |u: f32, len: i32, repeat: bool| {
                    let (i, t) = ((u - 0.5).floor(), u - 0.5 - (u - 0.5).floor());
                    let wrap = |i: i32| if repeat { i.rem_euclid(len) as usize } else { i.clamp(0, len - 1) as usize };
                    (wrap(i as i32), wrap(i as i32 + 1), t)
                };
                let mut scalar = [0u32; 64];
                PatternRow { data: &data, wide: 20, across: Axis::new(u0 - 0.5, a, 5, repeat.0), down: Axis::new(v0 - 0.5, b, 3, repeat.1), op: 255 }
                    .bilinear(&mut scalar);
                assert_eq!(out, scalar);
                for (i, got) in out.iter().enumerate() {
                    let (x0, x1, ax) = near(u0 + a * i as f32, 5, repeat.0);
                    let (y0, y1, ay) = near(v0 + b * i as f32, 3, repeat.1);
                    let at = |x: usize, y: usize, k: usize| f32::from(data[(y * 5 + x) * 4 + k]);
                    let mix = |p: f32, q: f32, t: f32| p + (q - p) * t;
                    for k in 0..4 {
                        let want = mix(mix(at(x0, y0, k), at(x1, y0, k), ax), mix(at(x0, y1, k), at(x1, y1, k), ax), ay);
                        let got = ((got >> (8 * k)) & 255) as f32;
                        assert!((got - want).abs() <= 2.0, "{a} {b} {repeat:?} pixel {i} canal {k}: {got} y {want}");
                    }
                }
            }
        }
    }

    /// La via rapida de las imagenes sin giro da lo mismo que la general.
    #[test]
    fn upright_rows_match_the_general_sampler() {
        let (w, h) = (37u32, 23u32);
        let data: Vec<u8> = (0..w * h * 4).map(|i| (i.wrapping_mul(2_654_435_761) >> 21) as u8).collect();
        let image = Image::new(w, h, data).unwrap();
        for (scale, dx) in [(1.0f32, 0.0f32), (1.0, 3.25), (0.5, 0.0), (0.37, -2.0), (1.4, 1.5)] {
            for opacity in [255, 100] {
                let make = |c: f32| PImage {
                    image: image.clone(),
                    inv: Transform { a: scale, b: 0.0, c, d: scale, e: dx, f: 0.0 },
                    quality: ImageQuality::Low,
                    src: (0.0, 0.0, w as f32, h as f32),
                    opacity,
                    wrap: None,
                };
                // Una inclinacion inapreciable obliga a usar la via general.
                let (fast, slow) = (make(0.0), make(1e-12));
                for y in 0..30 {
                    let (mut a, mut b) = (vec![0u32; 64], vec![0u32; 64]);
                    fast.shade(0, y, &mut a);
                    slow.shade(0, y, &mut b);
                    for (x, (p, q)) in a.iter().zip(&b).enumerate() {
                        let worst = p.to_le_bytes().iter().zip(q.to_le_bytes()).map(|(m, n)| m.abs_diff(n)).max().unwrap();
                        assert!(worst <= 2, "escala {scale}, desplazamiento {dx}, pixel ({x},{y}): {p:08x} {q:08x}");
                    }
                }
            }
        }
    }

    /// Las cuentas empaquetadas de la via sin giro son la interpolacion bilineal exacta, tambien
    /// en los bordes del recorte.
    #[test]
    fn upright_rows_are_exact_bilinear() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let (w, h) = (13u32, 9u32);
        let data: Vec<u8> = (0..w * h * 4).map(|_| next(256) as u8).collect();
        for round in 0..4000 {
            let (l, r) = (next(u64::from(w)) as i32, next(u64::from(w)) as i32);
            let (t, b) = (next(u64::from(h)) as i32, next(u64::from(h)) as i32);
            let within = ((l.min(r), l.max(r)), (t.min(b), t.max(b)));
            let step = [1.0, 0.25, 0.37, 1.9, -0.6, 3.0][round % 6];
            let (u, v) = (next(200) as f32 / 8.0 - 6.0, next(120) as f32 / 8.0 - 3.0);
            let (sl, sr) = (next(3) as f32, w as f32 - next(3) as f32);
            let op = [255, 90][round % 2];
            let mut out = [0u32; 24];
            upright_row(&data, (w, h), within, (u, step, v), 1.0, (sl, sr), op, &mut out);
            let fixed = |x: f32| (f64::from(x) * 65536.0).floor() as i64;
            let (mut x, mut at) = (fixed(u - 0.5), u);
            let fv = fixed(v - 0.5);
            let (y0, ay) = (fv >> 16, ((fv >> 8) & 255) as u32);
            for (i, got) in out.iter().enumerate() {
                let (x0, ax) = (x >> 16, ((x >> 8) & 255) as u32);
                let channel = |k: usize| {
                    let p = |x: i64, y: i64| {
                        let x = x.clamp(within.0.0.into(), within.0.1.into()) as usize;
                        let y = y.clamp(within.1.0.into(), within.1.1.into()) as usize;
                        u32::from(data[(y * w as usize + x) * 4 + k])
                    };
                    let row = |y: i64| p(x0, y) * (256 - ax) + p(x0 + 1, y) * ax;
                    ((row(y0) * (256 - ay) + row(y0 + 1) * ay + (1 << 15)) >> 16) as u8
                };
                let mut want = u32::from_le_bytes([channel(0), channel(1), channel(2), channel(3)]);
                if at < sl || at >= sr {
                    want = 0;
                } else if op < 255 {
                    want = scale_px(want, op);
                }
                assert_eq!(*got, want, "ronda {round}, pixel {i}: {within:?} u {u} v {v} paso {step}");
                at += step;
                x += (f64::from(step) * 65536.0).round() as i64;
            }
        }
    }
}
