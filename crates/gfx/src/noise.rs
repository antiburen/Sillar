//! El ruido de `feTurbulence`: el de Perlin con el generador, las tablas y las sumas que fija
//! Filter Effects, asi que una misma semilla da el mismo dibujo que en los demas navegadores.
//! No lee ningun pixel: su coste depende solo de la superficie y de las octavas.

use crate::geom::{IRect, Rect, Transform};

/// Octavas que cuentan: de la novena en adelante no cambian ni un nivel de 255.
pub const MAX_OCTAVES: u32 = 9;
/// Frecuencia y coordenada maximas: con mas no hay dibujo que distinguir, y las cuentas caben.
const MAX_FREQUENCY: f64 = 1.0e4;
const MAX_POINT: f64 = 1.0e7;

/// Los atributos de un `feTurbulence`, y como llevar un pixel a las coordenadas en que se dicen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turbulence {
    /// Frecuencias base en cada eje.
    pub frequency: (f32, f32),
    pub octaves: u32,
    /// La semilla, sin decimales.
    pub seed: i32,
    /// `fractalNoise`; si no, `turbulence`.
    pub fractal: bool,
    /// El mosaico que debe poder repetirse sin costuras (`stitchTiles`).
    pub stitch: Option<Rect>,
    /// De las coordenadas de la superficie a las del usuario.
    pub to_user: Transform,
}

const M: i64 = 2_147_483_647;

/// En cada eje, cuanto se vuelve atras y a partir de que celda.
type Wrap = [(i64, i64); 2];

fn random(seed: i64) -> i64 {
    let r = 16_807 * (seed % 127_773) - 2_836 * (seed / 127_773);
    if r <= 0 { r + M } else { r }
}

/// El reticulo de la norma: la permutacion y, en cada punto, un gradiente unitario por canal,
/// juntos (primero las cuatro `x`, luego las cuatro `y`) para sumar los cuatro canales a la vez.
struct Lattice {
    selector: [u8; 256],
    gradients: [[[f32; 4]; 2]; 256],
}

impl Lattice {
    fn new(seed: i32) -> Box<Lattice> {
        let mut seed = i64::from(seed);
        if seed <= 0 {
            seed = -(seed % (M - 1)) + 1;
        }
        seed = seed.min(M - 1);
        let mut out = Box::new(Lattice { selector: std::array::from_fn(|i| i as u8), gradients: [[[0.0; 4]; 2]; 256] });
        for channel in 0..4 {
            for point in &mut out.gradients {
                let mut v = [0.0f64; 2];
                for c in &mut v {
                    seed = random(seed);
                    *c = f64::from((seed % 512) as i32 - 256) / 256.0;
                }
                let length = v[0].hypot(v[1]);
                if length > 0.0 {
                    point[0][channel] = (v[0] / length) as f32;
                    point[1][channel] = (v[1] / length) as f32;
                }
            }
        }
        for i in (1..256).rev() {
            seed = random(seed);
            out.selector.swap(i, (seed % 256) as usize);
        }
        out
    }

    /// El ruido de un solo punto: la celda `cell` a la distancia `rx` de su borde. Lo mismo que
    /// `span` y su cuenta, sin preparar nada: para celdas que casi no se repiten.
    fn noise(&self, cell: i64, rx: f32, y: f64, wrap: Option<Wrap>) -> [f32; 4] {
        let back = |b: i64, wrap: Option<(i64, i64)>| match wrap {
            Some((size, limit)) if b >= limit => b.saturating_sub(size),
            _ => b,
        };
        let byte = |b: i64, axis: usize| (back(b, wrap.map(|w| w[axis])) & 255) as usize;
        let t = y + 4096.0;
        let whole = t as i64;
        let ry = (t - whole as f64) as f32;
        let (i, j) = (usize::from(self.selector[byte(cell, 0)]), usize::from(self.selector[byte(cell.saturating_add(1), 0)]));
        let (y0, y1) = (byte(whole, 1), byte(whole.saturating_add(1), 1));
        let corner = |a: usize, b: usize, x: f32, y: f32| -> [f32; 4] {
            let [gx, gy] = &self.gradients[usize::from(self.selector[(a + b) & 255])];
            std::array::from_fn(|c| gx[c] * x + gy[c] * y)
        };
        let mix = |t: f32, a: [f32; 4], b: [f32; 4]| -> [f32; 4] { std::array::from_fn(|c| a[c] + t * (b[c] - a[c])) };
        let sx = ease(rx);
        let top = mix(sx, corner(i, y0, rx, ry), corner(j, y0, rx - 1.0, ry));
        let bottom = mix(sx, corner(i, y1, rx, ry - 1.0), corner(j, y1, rx - 1.0, ry - 1.0));
        mix(ease(ry), top, bottom)
    }

    /// El ruido dentro de la celda `cell` de una fila de altura `y`. Con `wrap`, lo que pasa de su
    /// segundo valor vuelve atras el primero, en cada eje.
    fn span(&self, cell: i64, y: f64, wrap: Option<Wrap>) -> Span {
        let back = |b: i64, wrap: Option<(i64, i64)>| match wrap {
            Some((size, limit)) if b >= limit => b.saturating_sub(size),
            _ => b,
        };
        let byte = |b: i64, axis: usize| (back(b, wrap.map(|w| w[axis])) & 255) as usize;
        let t = y + 4096.0;
        let whole = t as i64;
        let ry = (t - whole as f64) as f32;
        let (i, j) = (usize::from(self.selector[byte(cell, 0)]), usize::from(self.selector[byte(cell.saturating_add(1), 0)]));
        let (y0, y1) = (byte(whole, 1), byte(whole.saturating_add(1), 1));
        let gradient = |a: usize, b: usize| &self.gradients[usize::from(self.selector[(a + b) & 255])];
        let (g00, g10, g01, g11) = (gradient(i, y0), gradient(j, y0), gradient(i, y1), gradient(j, y1));
        let sy = ease(ry);
        let mut span = Span { cell, y: y.to_bits(), a: [0.0; 4], b: [0.0; 4], c: [0.0; 4], d: [0.0; 4] };
        for c in 0..4 {
            // Cada esquina es lineal en la distancia `rx` a la celda: `k + gx·rx`.
            let k00 = g00[1][c] * ry;
            let k10 = g10[1][c] * ry - g10[0][c];
            let k01 = g01[1][c] * (ry - 1.0);
            let k11 = g11[1][c] * (ry - 1.0) - g11[0][c];
            span.a[c] = k00 + sy * (k01 - k00);
            span.b[c] = g00[0][c] + sy * (g01[0][c] - g00[0][c]);
            span.c[c] = (k10 - k00) + sy * ((k11 - k01) - (k10 - k00));
            span.d[c] = (g10[0][c] - g00[0][c]) + sy * ((g11[0][c] - g01[0][c]) - (g10[0][c] - g00[0][c]));
        }
        span
    }
}

/// La curva que suaviza el paso de una celda a otra.
fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// El ruido de los cuatro canales a lo largo de una celda: `a + rx·b + s(rx)·(c + rx·d)`. Los
/// pixeles seguidos suelen caer en la misma, y solo cambia `rx`.
#[derive(Clone, Copy)]
struct Span {
    cell: i64,
    /// La altura para la que vale.
    y: u64,
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
    d: [f32; 4],
}

impl Turbulence {
    /// Las frecuencias y el reticulo que se repite: con `stitchTiles`, las que caben un numero
    /// entero de veces en el mosaico.
    fn fitted(&self) -> ((f64, f64), Option<Wrap>) {
        let clamp = |v: f32| if v > 0.0 { f64::from(v).min(MAX_FREQUENCY) } else { 0.0 };
        let (mut fx, mut fy) = (clamp(self.frequency.0), clamp(self.frequency.1));
        let Some(tile) = self.stitch.filter(|t| t.w > 0.0 && t.h > 0.0) else { return ((fx, fy), None) };
        let fit = |f: f64, side: f64| {
            if f == 0.0 {
                return 0.0;
            }
            let (low, high) = ((side * f).floor() / side, (side * f).ceil() / side);
            if low > 0.0 && f / low < high / f { low } else { high }
        };
        // En un mosaico diminuto, la primera que cabe se dispara.
        (fx, fy) = (fit(fx, f64::from(tile.w)).min(MAX_FREQUENCY), fit(fy, f64::from(tile.h)).min(MAX_FREQUENCY));
        let axis = |from: f32, side: f32, f: f64| {
            // Un mosaico enorme satura: nada se desborda.
            let size = (f64::from(side) * f + 0.5) as i64;
            (size, ((f64::from(from) * f + 4096.0) as i64).saturating_add(size))
        };
        ((fx, fy), Some([axis(tile.x, tile.w, fx), axis(tile.y, tile.h, fy)]))
    }

    /// El ruido de la superficie `at`, en BGRA premultiplicado.
    pub(crate) fn pixels(&self, at: IRect) -> Vec<u8> {
        let (w, h) = (at.w.max(0) as usize, at.h.max(0) as usize);
        let mut out = vec![0u8; w * h * 4];
        let lattice = Lattice::new(self.seed);
        let (frequency, wrap) = self.fitted();
        let octaves = self.octaves.min(MAX_OCTAVES);
        let t = self.to_user;
        let finite = |v: f64| if v.is_finite() { v.clamp(-MAX_POINT, MAX_POINT) } else { 0.0 };
        // Celdas que se avanzan por pixel en la primera octava.
        let step = (f64::from(t.a) * frequency.0).abs();
        const NONE: Span = Span { cell: i64::MIN, y: 0, a: [0.0; 4], b: [0.0; 4], c: [0.0; 4], d: [0.0; 4] };
        for (row, line) in out.chunks_exact_mut(w.max(1) * 4).enumerate() {
            let y = f64::from(at.y) + row as f64;
            let mut spans = [NONE; MAX_OCTAVES as usize];
            for (column, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x = f64::from(at.x) + column as f64;
                // Como los demas: el punto es la esquina del pixel, corrida una unidad.
                let ux = finite(f64::from(t.a) * x + f64::from(t.c) * y + f64::from(t.e) + 1.0);
                let uy = finite(f64::from(t.b) * x + f64::from(t.d) * y + f64::from(t.f) + 1.0);
                let (mut px_, mut py) = (ux * frequency.0, uy * frequency.1);
                let mut sum = [0.0f32; 4];
                let mut weight = 1.0f32;
                let mut wrap = wrap;
                let mut across = step;
                for span in spans.iter_mut().take(octaves as usize) {
                    let shifted = px_ + 4096.0;
                    let cell = shifted as i64;
                    let rx = (shifted - cell as f64) as f32;
                    // Con celdas de menos de cuatro pixeles, prepararlas cuesta mas de lo que ahorra.
                    let v: [f32; 4] = if across > 0.25 {
                        lattice.noise(cell, rx, py, wrap)
                    } else {
                        if span.cell != cell || span.y != py.to_bits() {
                            *span = lattice.span(cell, py, wrap);
                        }
                        let s = ease(rx);
                        std::array::from_fn(|c| span.a[c] + rx * span.b[c] + s * (span.c[c] + rx * span.d[c]))
                    };
                    for c in 0..4 {
                        sum[c] += if self.fractal { v[c] } else { v[c].abs() } * weight;
                    }
                    across *= 2.0;
                    px_ *= 2.0;
                    py *= 2.0;
                    weight *= 0.5;
                    if let Some(w) = &mut wrap {
                        for (size, limit) in w {
                            (*size, *limit) = (size.saturating_mul(2), limit.saturating_mul(2).saturating_sub(4096));
                        }
                    }
                }
                let value = |s: f32| {
                    let v = if self.fractal { (s * 255.0 + 255.0) / 2.0 } else { s * 255.0 };
                    (v.clamp(0.0, 255.0) + 0.5) as u32
                };
                let [r, g, b, a] = sum.map(value);
                let premul = |c: u32| ((c * a + 127) / 255) as u8;
                *px = [premul(b), premul(g), premul(r), a as u8];
            }
        }
        out
    }
}
