//! Esquinas con forma (css-borders-4, `corner-shape`): la superelipse, el contorno de una caja y
//! sus interiores y exteriores (3.9.4), el tope de las esquinas opuestas (3.9.5) y la
//! interpolacion (3.9.6). Solo geometria: la usan el estilo, el layout, la pintura y el navegador.
//!
//! Orden de las esquinas: superior izquierda, superior derecha, inferior derecha, inferior
//! izquierda. Orden de los margenes: arriba, derecha, abajo, izquierda (positivo, hacia dentro).
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

/// El parametro de `round`, el inicial: una elipse.
pub const ROUND: f32 = 1.0;
/// Con un parametro asi de grande la curva ya es la recta (`square` o `notch`).
const STRAIGHT: f64 = 20.0;
/// Mayor medida que se acepta, en pixeles: mas no se ve y evita desbordes.
pub const MAX_SIZE: f32 = 1e7;
/// Tramos de media curva de una esquina.
const MIN_STEPS: usize = 8;
const MAX_STEPS: usize = 40;

type P = (f64, f64);

/// Las cuatro esquinas de una caja: radios ya usados (x, y) y parametro de la superelipse.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Corners {
    pub radii: [(f32, f32); 4],
    pub k: [f32; 4],
}

/// Todas son elipses, o no hay ninguna que se curve: lo de siempre.
pub fn is_round(k: [f32; 4]) -> bool {
    k == [ROUND; 4]
}

/// La media esquina normalizada: donde la curva cruza la diagonal, de 0 (`notch`) a 1 (`square`).
pub fn half_corner(k: f32) -> f64 {
    if k == f32::INFINITY {
        return 1.0;
    }
    if k == f32::NEG_INFINITY || k.is_nan() {
        return 0.0;
    }
    let convex = 0.5f64.powf(f64::from(-k.abs()).exp2());
    if k < 0.0 { 1.0 - convex } else { convex }
}

/// La inversa de [`half_corner`].
pub fn from_half_corner(v: f64) -> f32 {
    if v <= 0.0 {
        return f32::NEG_INFINITY;
    }
    if v >= 1.0 {
        return f32::INFINITY;
    }
    if v == 0.5 {
        return 0.0;
    }
    let convex = if v < 0.5 { 1.0 - v } else { v };
    let k = (0.5f64.ln() / convex.ln()).log2() as f32;
    if v < 0.5 { -k } else { k }
}

/// Entre los parametros `a` y `b`, por la media esquina.
pub fn interpolate(a: f32, b: f32, t: f32) -> f32 {
    if a == b || t == 0.0 {
        return a;
    }
    if t == 1.0 {
        return b;
    }
    let (x, y) = (half_corner(a), half_corner(b));
    from_half_corner(x + (y - x) * f64::from(t))
}

fn clean(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-MAX_SIZE, MAX_SIZE)
    } else if v > 0.0 {
        MAX_SIZE
    } else {
        0.0
    }
}

/// Por cuanto hay que multiplicar los radios de una caja de `w` por `h` para que no se solapen las
/// esquinas de un mismo lado y, si alguna es concava, tampoco las opuestas.
pub fn scale_factor(w: f32, h: f32, radii: [(f32, f32); 4], k: [f32; 4]) -> f32 {
    let (w, h) = (clean(w).max(0.0), clean(h).max(0.0));
    let r = radii.map(|(x, y)| (clean(x).max(0.0), clean(y).max(0.0)));
    let ratio = |len: f32, a: f32, b: f32| if a + b > len && a + b > 0.0 { len / (a + b) } else { 1.0 };
    let adjacent = ratio(w, r[0].0, r[1].0).min(ratio(w, r[3].0, r[2].0)).min(ratio(h, r[0].1, r[3].1)).min(ratio(h, r[1].1, r[2].1));
    if !k.iter().any(|&k| k < 0.0) {
        return adjacent;
    }
    let (w, h) = (f64::from(w), f64::from(h));
    let hull = |c: usize| -> Vec<P> {
        let (rx, ry) = (f64::from(r[c].0), f64::from(r[c].1));
        if rx <= 0.0 || ry <= 0.0 {
            return Vec::new();
        }
        let (start, end, center) = match c {
            0 => ((0.0, ry), (rx, 0.0), (rx, ry)),
            1 => ((w - rx, 0.0), (w, ry), (w - rx, ry)),
            2 => ((w, h - ry), (w - rx, h), (w - rx, h - ry)),
            _ => ((rx, h), (0.0, h - ry), (rx, h - ry)),
        };
        let mut unit = vec![(1.0, 1.0), (1.0, 0.0)];
        if k[c] < 0.0 {
            // La tangente en la media esquina corta los dos lados que salen del centro.
            let cut = 2.0 * half_corner(k[c]);
            unit.extend([(cut, 0.0), (0.0, cut)]);
        }
        unit.push((0.0, 1.0));
        unit.into_iter().map(|p| map(p, start, end, center)).collect()
    };
    let mut factor = f64::from(adjacent);
    for (a, b) in [(hull(0), hull(2)), (hull(1), hull(3))] {
        if a.is_empty() || b.is_empty() {
            continue;
        }
        let meet = |s: f64| {
            let scaled = |p: &[P]| -> Vec<P> { p.iter().map(|q| (p[0].0 + (q.0 - p[0].0) * s, p[0].1 + (q.1 - p[0].1) * s)).collect() };
            overlap(&scaled(&a), &scaled(&b))
        };
        if meet(1.0) {
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..40 {
                let mid = (low + high) / 2.0;
                if meet(mid) {
                    high = mid;
                } else {
                    low = mid;
                }
            }
            factor = factor.min(low);
        }
    }
    factor as f32
}

/// Dos poligonos convexos comparten area (tocarse no cuenta).
fn overlap(a: &[P], b: &[P]) -> bool {
    let apart = |of: &[P]| {
        (0..of.len()).any(|i| {
            let (p, q) = (of[i], of[(i + 1) % of.len()]);
            let n = (p.1 - q.1, q.0 - p.0);
            let len = n.0.hypot(n.1);
            if len <= 1e-12 {
                return false;
            }
            let range = |poly: &[P]| poly.iter().map(|v| (v.0 * n.0 + v.1 * n.1) / len).fold((f64::MAX, f64::MIN), |r, d| (r.0.min(d), r.1.max(d)));
            let (x, y) = (range(a), range(b));
            x.1 <= y.0 + 1e-7 || y.1 <= x.0 + 1e-7
        })
    };
    !apart(a) && !apart(b)
}

fn map(p: P, start: P, end: P, center: P) -> P {
    (center.0 + (end.0 - center.0) * p.0 + (start.0 - center.0) * p.1, center.1 + (end.1 - center.1) * p.0 + (start.1 - center.1) * p.1)
}

fn add(p: P, v: P, s: f64) -> P {
    (p.0 + v.0 * s, p.1 + v.1 * s)
}

fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}

fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn cross(a: P, b: P) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

fn unit(v: P) -> P {
    let l = v.0.hypot(v.1);
    if l == 0.0 { v } else { (v.0 / l, v.1 / l) }
}

/// Corte de la recta por `p` con direccion `d` y la recta por `q` con direccion `e`: el parametro
/// sobre la primera y el punto.
fn meet(p: P, d: P, q: P, e: P) -> Option<(f64, P)> {
    let c = cross(d, e);
    if c.abs() <= 1e-9 * d.0.hypot(d.1) * e.0.hypot(e.1) {
        return None;
    }
    let t = cross(sub(q, p), e) / c;
    Some((t, add(p, d, t)))
}

/// El radio de una esquina al expandirla `outset` (3): un radio pequeño no crece tanto como el
/// margen. `coverage` dice cuanto de la caja cubre.
fn adjusted_radius(coverage: f64, radius: f64, outset: f64) -> f64 {
    if radius > outset || coverage > 1.0 {
        return radius + outset;
    }
    let ratio = radius / outset;
    radius + outset * (1.0 - (1.0 - ratio).powi(3) * (1.0 - coverage.powi(3)))
}

/// Lo que se recorta de una esquina (3.9.4.2): la curva desde el lado anterior hasta el siguiente.
struct Corner {
    /// Radios a lo largo de los dos lados: el de donde empieza y el de donde acaba.
    start_radius: f64,
    end_radius: f64,
    start_inset: f64,
    end_inset: f64,
    /// La esquina del rectangulo de destino.
    target: P,
    /// Hacia donde sale cada lado desde la esquina.
    v3: P,
    v2: P,
}

impl Corner {
    fn path(&self, k: f64) -> Option<Vec<P>> {
        let Corner { start_radius: sr, end_radius: er, start_inset: si, end_inset: ei, target, v3, v2 } = *self;
        if sr <= 0.0 || er <= 0.0 || k >= STRAIGHT {
            return None;
        }
        let outer = add(add(target, v3, -ei), v2, -si);
        let original_start = add(outer, v3, er);
        let original_end = add(outer, v2, sr);
        let half = half_corner(k as f32);
        let control = (half / (std::f64::consts::SQRT_2 - 1.0) - std::f64::consts::FRAC_1_SQRT_2).clamp(0.0, 1.0);
        let diff = (ei - si).clamp(-sr, er);
        if k <= 0.0 && (diff == -sr || diff == er) {
            return None;
        }
        let (mut cs, mut ce) = (control, control);
        if diff != 0.0 {
            let root = (sr * sr + er * er - diff * diff).max(0.0).sqrt();
            let (nx, ny) = (er * diff + sr * root, -sr * diff + er * root);
            let d = sr * ny + er * nx;
            if d != 0.0 {
                let bevel = sr * ny / d;
                cs = if k < 0.0 { bevel * (2.0 * control) } else { 1.0 - (1.0 - bevel) * (2.0 * (1.0 - control)) };
                ce = 2.0 * control - cs;
            }
        }
        let ns = unit(((1.0 - cs) * sr, cs * er));
        let ne = unit((ce * sr, (1.0 - ce) * er));
        let normal = |n: P| add((v3.0 * n.0, v3.1 * n.0), v2, n.1);
        let (ns, ne) = (normal(ns), normal(ne));
        let mut start = add(original_start, ns, si);
        let mut end = add(original_end, ne, ei);
        let start_tangent = (ns.1, -ns.0);
        let end_tangent = (-ne.1, ne.0);
        let (mut miter_start, mut miter_end) = (start, end);
        if si < 0.0 {
            miter_start = meet(start, start_tangent, target, v3).map_or(start, |m| m.1);
            if k >= 0.0 {
                start = miter_start;
            }
        }
        if ei < 0.0 {
            miter_end = meet(end, end_tangent, target, v2).map_or(end, |m| m.1);
            if k >= 0.0 {
                end = miter_end;
            }
        }
        // Una curva concava que crece mas que su radio se cruza consigo misma.
        let mut knot = None;
        if k < 0.0 && si < 0.0 && ei < 0.0 {
            let segment = |a: P, b: P, c: P, d: P| meet(a, sub(b, a), c, sub(d, c)).filter(|m| (0.0..=1.0).contains(&m.0)).map(|m| m.1);
            if -ei >= sr {
                knot = segment(miter_start, start, miter_end, end);
            }
            if knot.is_none() && -si >= er {
                knot = segment(miter_end, end, miter_start, start);
            }
        }
        let height = dot(sub(end, start), v2);
        if knot.is_none() && (height <= 0.0 || dot(sub(start, end), v3) <= 0.0) {
            return None;
        }
        let corner = add(end, v2, -height);
        let center = add(start, v2, height);
        let steps = (((sr.max(er) - si.min(ei).min(0.0)).sqrt() * 1.5) as usize).clamp(MIN_STEPS, MAX_STEPS);
        let mut path = vec![miter_start];
        if let Some(p) = knot {
            path.push(p);
        } else if k <= -STRAIGHT {
            path.push(center);
        } else if k >= 0.0 || k <= -1.0 {
            let n = k.abs().exp2();
            let around = if k < 0.0 { corner } else { center };
            // Media curva hasta la diagonal, mas densa junto a ella; la otra es su espejo.
            let top = 0.5f64.powf(n.recip());
            let first: Vec<P> = (0..=steps)
                .map(|i| {
                    let s = 1.0 - i as f64 / steps as f64;
                    let x = top * (1.0 - s * s);
                    (x, (1.0 - x.powf(n)).powf(n.recip()))
                })
                .collect();
            path.extend(first.iter().map(|&p| map(p, start, end, around)));
            path.extend(first.iter().rev().skip(1).map(|&(x, y)| map((y, x), start, end, around)));
        } else {
            match meet(start, start_tangent, end, end_tangent).filter(|_| cross(start_tangent, end_tangent).abs() > 1e-3) {
                Some((_, around)) => path.extend((0..=2 * steps).map(|i| {
                    let a = i as f64 / (2 * steps) as f64 * std::f64::consts::FRAC_PI_2;
                    map((1.0 - a.cos(), 1.0 - a.sin()), start, end, around)
                })),
                None => path.extend([start, end]),
            }
        }
        path.push(miter_end);
        Some(path)
    }
}

/// Un contorno de una caja: en cada fila, lo que queda entre lo que recortan las esquinas de la
/// izquierda y las de la derecha.
#[derive(Clone, Debug, Default)]
pub struct Contour {
    /// Rectangulo de destino: izquierda, arriba, derecha, abajo.
    rect: [f64; 4],
    /// Tramos de las curvas de cada lado (izquierda, derecha), con la primera `y` menor.
    sides: [Vec<(P, P)>; 2],
}

impl Contour {
    /// El contorno de la caja de borde de `w` por `h` (con la esquina en el origen), metido
    /// `insets` por cada lado (negativo, hacia fuera).
    pub fn new(w: f32, h: f32, corners: &Corners, insets: [f32; 4]) -> Contour {
        let (w, h) = (f64::from(clean(w).max(0.0)), f64::from(clean(h).max(0.0)));
        let [it, ir, ib, il] = insets.map(|v| f64::from(clean(v)));
        let rect = [il, it, w - ir, h - ib];
        let mut out = Contour { rect, sides: Default::default() };
        if rect[2] <= rect[0] || rect[3] <= rect[1] {
            out.rect = [il, it, il, it];
            return out;
        }
        for c in 0..4 {
            let r = (f64::from(clean(corners.radii[c].0).max(0.0)), f64::from(clean(corners.radii[c].1).max(0.0)));
            let k = f64::from(corners.k[c]);
            if r.0 <= 0.0 || r.1 <= 0.0 || k.is_nan() {
                continue;
            }
            // Los margenes en x y en y de esta esquina, corregidos al crecer.
            let (ix, iy) = (if c == 0 || c == 3 { il } else { ir }, if c < 2 { it } else { ib });
            let coverage = 2.0 * (r.0 / w).min(r.1 / h);
            let ix = r.0 - adjusted_radius(coverage, r.0, -ix);
            let iy = r.1 - adjusted_radius(coverage, r.1, -iy);
            let corner = match c {
                0 => Corner { start_radius: r.0, end_radius: r.1, start_inset: ix, end_inset: iy, target: (rect[0], rect[1]), v3: (0.0, 1.0), v2: (1.0, 0.0) },
                1 => Corner { start_radius: r.1, end_radius: r.0, start_inset: iy, end_inset: ix, target: (rect[2], rect[1]), v3: (-1.0, 0.0), v2: (0.0, 1.0) },
                2 => {
                    Corner { start_radius: r.0, end_radius: r.1, start_inset: ix, end_inset: iy, target: (rect[2], rect[3]), v3: (0.0, -1.0), v2: (-1.0, 0.0) }
                }
                _ => Corner { start_radius: r.1, end_radius: r.0, start_inset: iy, end_inset: ix, target: (rect[0], rect[3]), v3: (1.0, 0.0), v2: (0.0, -1.0) },
            };
            let Some(mut path) = corner.path(k) else { continue };
            // Los extremos se prolongan hacia la esquina, para que lo recortado llegue a ella.
            let far = 4.0 * f64::from(MAX_SIZE);
            if let (Some(&first), Some(&last)) = (path.first(), path.last()) {
                path.insert(0, add(first, corner.v2, -far));
                path.push(add(last, corner.v3, -far));
            }
            let side = &mut out.sides[usize::from(c == 1 || c == 2)];
            side.extend(path.windows(2).filter(|s| s[0].1 != s[1].1).map(|s| if s[0].1 < s[1].1 { (s[0], s[1]) } else { (s[1], s[0]) }));
        }
        for side in &mut out.sides {
            side.sort_by(|a, b| a.0.1.total_cmp(&b.0.1));
        }
        out
    }

    fn x_at(s: &(P, P), y: f64) -> f64 {
        s.0.0 + (s.1.0 - s.0.0) * (y - s.0.1) / (s.1.1 - s.0.1)
    }

    /// Los limites de la fila a la altura `y` segun los tramos `active`.
    fn limit<'a>(&self, side: usize, y: f64, active: impl Iterator<Item = &'a (P, P)>) -> f64 {
        let xs = active.map(|s| Self::x_at(s, y));
        if side == 0 { xs.fold(self.rect[0], f64::max) } else { xs.fold(self.rect[2], f64::min) }
    }

    /// Lo que cubre la fila a la altura `y`: de donde a donde en x.
    pub fn span(&self, y: f32) -> Option<(f32, f32)> {
        let y = f64::from(y);
        if y < self.rect[1] || y >= self.rect[3] {
            return None;
        }
        let at = |side: usize| self.limit(side, y, self.sides[side].iter().filter(|s| s.0.1 <= y && y < s.1.1));
        let (l, r) = (at(0), at(1));
        (l < r).then_some((l as f32, r as f32))
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.span(y).is_some_and(|(l, r)| x >= l && x < r)
    }

    /// El contorno como un poligono: baja por la derecha y sube por la izquierda.
    pub fn polygon(&self) -> Vec<(f32, f32)> {
        let [left, top, right, bottom] = self.rect;
        if right <= left || bottom <= top {
            return Vec::new();
        }
        let mut ys: Vec<f64> = self.sides.iter().flatten().flat_map(|s| [s.0.1, s.1.1]).filter(|y| *y > top && *y < bottom).collect();
        ys.extend([top, bottom]);
        ys.sort_by(f64::total_cmp);
        ys.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        let mut rows: Vec<(f64, f64, f64)> = Vec::with_capacity(3 * ys.len());
        let mut next = [0usize; 2];
        let mut active: [Vec<(P, P)>; 2] = Default::default();
        for pair in ys.windows(2) {
            let mid = (pair[0] + pair[1]) / 2.0;
            for side in 0..2 {
                while let Some(s) = self.sides[side].get(next[side]).filter(|s| s.0.1 <= mid) {
                    active[side].push(*s);
                    next[side] += 1;
                }
                active[side].retain(|s| s.1.1 > mid);
            }
            for y in [pair[0], mid, pair[1]] {
                let (mut l, mut r) = (self.limit(0, y, active[0].iter()), self.limit(1, y, active[1].iter()));
                if l > r {
                    let m = ((l + r) / 2.0).clamp(left, right);
                    (l, r) = (m, m);
                }
                rows.push((y, l, r));
            }
        }
        let mut out: Vec<(f32, f32)> = Vec::with_capacity(2 * rows.len());
        let mut push = |p: (f32, f32)| {
            if out.last() == Some(&p) {
                return;
            }
            // Los puntos en la recta que une a sus vecinos sobran.
            while let [.., a, b] = out[..] {
                let (u, v) = ((b.0 - a.0, b.1 - a.1), (p.0 - b.0, p.1 - b.1));
                if (u.0 * v.1 - u.1 * v.0).abs() > 1e-3 * u.0.hypot(u.1).max(v.0.hypot(v.1)) || u.0 * v.0 + u.1 * v.1 < 0.0 {
                    break;
                }
                out.pop();
            }
            out.push(p);
        };
        rows.iter().for_each(|&(y, _, r)| push((r as f32, y as f32)));
        rows.iter().rev().for_each(|&(y, l, _)| push((l as f32, y as f32)));
        out
    }
}

#[cfg(test)]
mod tests;
