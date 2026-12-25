//! `feDiffuseLighting` y `feSpecularLighting`: el alfa de la entrada como relieve, iluminado por
//! una luz lejana, un punto o un foco, con las formulas de Filter Effects. El alfa puede ser el
//! de lo que la pagina no lee: todo pixel hace las mismas cuentas, y ninguna llega a numeros
//! subnormales, que tardarian mucho mas.

use crate::geom::{Color, IRect, Rect};

/// La fuente de luz, en las coordenadas de la superficie.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Light {
    /// Direccion hacia la luz, unitaria.
    Distant([f32; 3]),
    Point([f32; 3]),
    Spot {
        from: [f32; 3],
        /// Hacia donde apunta.
        to: [f32; 3],
        exponent: f32,
        /// Coseno del medio angulo del cono; -1 sin limite.
        cone: f32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lighting {
    pub light: Light,
    /// Alto que da un alfa entero, en pixeles.
    pub surface_scale: f32,
    pub constant: f32,
    /// Con exponente, especular; sin el, difusa.
    pub specular: Option<f32>,
    pub color: Color,
}

const LIMIT: f32 = 1.0e6;

/// Lo que no llega a una milesima cuenta como 0: asi ningun producto es subnormal.
pub(crate) fn steady(v: f32) -> f32 {
    if v.is_finite() && v.abs() >= 1.0e-3 { v.clamp(-LIMIT, LIMIT) } else { 0.0 }
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1.0e-6);
    v.map(|c| c / length)
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `x^e` con `x` de 0 a 1, sin salirse de los numeros normales.
fn power(x: f32, e: f32) -> f32 {
    (e * x.clamp(1.0e-6, 1.0).log2()).max(-24.0).exp2()
}

/// Sobel: la pendiente a traves de las tres lineas `lines`, cuya propia es `own`, con la
/// diferencia tomada a `step` pasos. En un borde, la linea que falta no cuenta, la diferencia es
/// de un solo paso y el factor lo compensa, como en la tabla de la norma.
#[inline]
fn slope(lines: [usize; 3], own: usize, step: usize, sample: impl Fn(usize) -> f32) -> f32 {
    if step == 0 {
        return 0.0;
    }
    let weights = [f32::from(u8::from(lines[0] != own)), 2.0, f32::from(u8::from(lines[2] != own))];
    let sum = weights[0] * sample(lines[0]) + weights[1] * sample(lines[1]) + weights[2] * sample(lines[2]);
    sum * 2.0 / ((weights[0] + weights[1] + weights[2]) * step as f32)
}

impl Lighting {
    /// Ilumina el relieve de `src` (que cubre `at`) dentro de `area`, que es la imagen de
    /// entrada: en sus bordes la pendiente se mide hacia dentro.
    pub(crate) fn apply(&self, src: &[u8], at: IRect, area: Rect) -> Vec<u8> {
        let (w, h) = (at.w.max(0) as usize, at.h.max(0) as usize);
        let mut out = vec![0u8; w * h * 4];
        // Donde empieza y acaba `area` en la superficie.
        let edge = |v: f32, low: i32, high: i32| (v.clamp(low as f32, high as f32) - low as f32) as usize;
        let (left, right) = (edge(area.x, at.x, at.right()), edge(area.right(), at.x, at.right()));
        let (top, bottom) = (edge(area.y, at.y, at.bottom()), edge(area.bottom(), at.y, at.bottom()));
        if left >= right || top >= bottom {
            return out;
        }
        let scale = steady(self.surface_scale);
        let constant = steady(self.constant).max(0.0);
        // Las coordenadas de la luz tambien: una diminuta daria subnormales segun el alfa.
        let tidy = |v: [f32; 3]| v.map(steady);
        let light = match self.light {
            Light::Distant(d) => Light::Distant(tidy(d)),
            Light::Point(p) => Light::Point(tidy(p)),
            Light::Spot { from, to, exponent, cone } => Light::Spot { from: tidy(from), to: tidy(to), exponent: steady(exponent), cone },
        };
        let color = [self.color.r, self.color.g, self.color.b].map(|c| f32::from(c) / 255.0);
        let alpha = |x: usize, y: usize| f32::from(src[(y * w + x) * 4 + 3]) / 255.0;
        for y in top..bottom {
            // Las filas de arriba, la propia y la de abajo; en un borde, la propia.
            let rows = [y.saturating_sub(1).max(top), y, (y + 1).min(bottom - 1)];
            for x in left..right {
                let columns = [x.saturating_sub(1).max(left), x, (x + 1).min(right - 1)];
                let dx = slope(rows, y, columns[2] - columns[0], |row| alpha(columns[2], row) - alpha(columns[0], row));
                let dy = slope(columns, x, rows[2] - rows[0], |column| alpha(column, rows[2]) - alpha(column, rows[0]));
                let normal = unit([-scale * dx, -scale * dy, 1.0]);
                let here = [(at.x + x as i32) as f32 + 0.5, (at.y + y as i32) as f32 + 0.5, scale * alpha(x, y)];
                let towards = |p: [f32; 3]| unit([p[0] - here[0], p[1] - here[1], p[2] - here[2]]);
                let (l, lit) = match light {
                    Light::Distant(d) => (d, color),
                    Light::Point(p) => (towards(p), color),
                    Light::Spot { from, to, exponent, cone } => {
                        let l = towards(from);
                        let axis = unit([to[0] - from[0], to[1] - from[1], to[2] - from[2]]);
                        let inside = -dot(l, axis);
                        // El borde del cono, suavizado.
                        let soft = if cone <= -1.0 { 1.0 } else { ((inside - cone) / 0.016).clamp(0.0, 1.0) };
                        // Sin ramas que dependan de lo pintado: la potencia se calcula siempre.
                        let strength = power(inside, exponent) * soft * f32::from(u8::from(inside > 0.0));
                        (l, color.map(|c| c * strength))
                    }
                };
                let amount = match self.specular {
                    None => constant * dot(normal, l).max(0.0),
                    Some(e) => {
                        let halfway = unit([l[0], l[1], l[2] + 1.0]);
                        let facing = dot(normal, halfway);
                        constant * power(facing, e) * f32::from(u8::from(facing > 0.0))
                    }
                };
                let channel = |c: f32| ((amount * c).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                let [r, g, b] = lit.map(channel);
                let a = if self.specular.is_some() { r.max(g).max(b) } else { 255 };
                // El color especular ya va dentro de su alfa (premultiplicado es el mismo).
                let i = (y * w + x) * 4;
                out[i..i + 4].copy_from_slice(&[b, g, r, a]);
            }
        }
        out
    }
}
