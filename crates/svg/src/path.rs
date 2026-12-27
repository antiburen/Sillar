//! Datos de trazado (`d`), listas de puntos y transformaciones de SVG.

use sillar_css::values::PathData;
use sillar_gfx::{Path, Transform};

/// Puntos maximos de un trazado.
const MAX_POINTS: usize = 1 << 20;

/// Lector de numeros separados por espacios o comas, con la sintaxis compacta de SVG.
pub(crate) struct Numbers<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Numbers<'a> {
    pub fn new(s: &'a str) -> Self {
        Self { s: s.as_bytes(), i: 0 }
    }
    fn skip(&mut self) {
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace() || *c == b',') {
            self.i += 1;
        }
    }
    fn command(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.s.get(self.i)?;
        c.is_ascii_alphabetic().then(|| {
            self.i += 1;
            c
        })
    }
    fn digits(&mut self) -> usize {
        let a = self.i;
        while self.s.get(self.i).is_some_and(u8::is_ascii_digit) {
            self.i += 1;
        }
        self.i - a
    }
    pub fn number(&mut self) -> Option<f32> {
        self.skip();
        let start = self.i;
        if matches!(self.s.get(self.i), Some(b'+' | b'-')) {
            self.i += 1;
        }
        let mut n = self.digits();
        if self.s.get(self.i) == Some(&b'.') {
            self.i += 1;
            n += self.digits();
        }
        if n == 0 {
            self.i = start;
            return None;
        }
        if matches!(self.s.get(self.i), Some(b'e' | b'E')) {
            let mark = self.i;
            self.i += 1;
            if matches!(self.s.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if self.digits() == 0 {
                self.i = mark;
            }
        }
        let v: f32 = std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()?;
        v.is_finite().then(|| v.clamp(-1e7, 1e7))
    }
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.s.get(self.i)?;
        self.i += 1;
        match c {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }
    /// Los numeros de la orden `cmd` (los indicadores de un arco, como 0 o 1); `None` si faltan o
    /// no es una orden.
    fn args(&mut self, cmd: u8) -> Option<[f32; 7]> {
        let count = match cmd.to_ascii_uppercase() {
            b'Z' => 0,
            b'H' | b'V' => 1,
            b'M' | b'L' | b'T' => 2,
            b'S' | b'Q' => 4,
            b'C' => 6,
            b'A' => 7,
            _ => return None,
        };
        let arc = cmd.eq_ignore_ascii_case(&b'A');
        let mut out = [0.0; 7];
        for (i, v) in out.iter_mut().enumerate().take(count) {
            *v = if arc && (i == 3 || i == 4) { f32::from(u8::from(self.flag()?)) } else { self.number()? };
        }
        Some(out)
    }
}

/// El trazado de unos datos de `path()` de CSS, orden a orden y sin pasar por texto.
pub fn from_data(data: &PathData) -> Path {
    let mut pen = Pen::default();
    let PathData::Path(list) = data else { return pen.path };
    if !list.first().is_some_and(|s| s.command.eq_ignore_ascii_case(&b'M')) {
        return pen.path;
    }
    let mut joints = Vec::new();
    for s in list.iter() {
        // Los mismos limites que al leer el atributo. Al mezclar dos trazados con un avance
        // infinito puede salir `NaN`, que acotarlo no quita.
        if pen.path.points.len() > MAX_POINTS || s.args.iter().any(|v| !v.is_finite()) || !pen.run(s.command, s.args.map(|v| v.clamp(-1e7, 1e7)), &mut joints) {
            break;
        }
    }
    pen.path
}

/// Trazado del atributo `d`. Ante un error se conserva lo leido hasta ahi.
pub(crate) fn parse_path(d: &str) -> Path {
    parse_with_joints(d, &mut Vec::new())
}

/// Las ordenes de [`parse_path`] que acaban en un punto que no es un vertice del trazado: todas
/// las curvas de un arco menos la ultima.
pub(super) fn path_joints(d: &str) -> Vec<usize> {
    let mut joints = Vec::new();
    parse_with_joints(d, &mut joints);
    joints
}

fn parse_with_joints(d: &str, joints: &mut Vec<usize>) -> Path {
    let mut pen = Pen::default();
    let mut n = Numbers::new(d);
    let mut cmd = match n.command() {
        Some(c @ (b'M' | b'm')) => c,
        _ => return pen.path,
    };
    let mut first = true;
    while pen.path.points.len() <= MAX_POINTS {
        if !first {
            match n.command() {
                Some(c) => cmd = c,
                None => {
                    // Repeticion implicita; tras `M` equivale a `L`.
                    cmd = match cmd {
                        b'M' => b'L',
                        b'm' => b'l',
                        b'Z' | b'z' => break,
                        c => c,
                    };
                }
            }
        }
        first = false;
        let Some(v) = n.args(cmd) else { break };
        if !pen.run(cmd, v, joints) {
            break;
        }
    }
    pen.path
}

/// Lo que se recuerda entre una orden y la siguiente al recorrer un trazado.
#[derive(Default)]
struct Pen {
    path: Path,
    at: (f32, f32),
    /// Principio del subtrazado, al que vuelve `Z`.
    start: (f32, f32),
    /// Ultimo punto de control y si era de una cubica (`true`) o de una cuadratica.
    ctrl: Option<(f32, f32, bool)>,
    open: bool,
}

impl Pen {
    /// Hace una orden con sus numeros; `false` si no es una orden.
    fn run(&mut self, cmd: u8, v: [f32; 7], joints: &mut Vec<usize>) -> bool {
        let (x, y) = self.at;
        let (ox, oy) = if cmd.is_ascii_lowercase() { (x, y) } else { (0.0, 0.0) };
        let up = cmd.to_ascii_uppercase();
        if up != b'M' && up != b'Z' && !self.open {
            self.path.move_to(x, y);
            self.open = true;
        }
        let pair = |i: usize| (ox + v[i], oy + v[i + 1]);
        // El primer control de `S` y `T`: el reflejo del ultimo, si era del mismo tipo.
        let last = self.ctrl;
        let mirrored = |cubic: bool| match last {
            Some((cx, cy, c)) if c == cubic => (2.0 * x - cx, 2.0 * y - cy),
            _ => (x, y),
        };
        let mut ctrl = None;
        match up {
            b'M' => {
                self.at = pair(0);
                self.start = self.at;
                self.path.move_to(self.at.0, self.at.1);
                self.open = true;
            }
            b'L' | b'H' | b'V' => {
                self.at = match up {
                    b'L' => pair(0),
                    b'H' => (ox + v[0], y),
                    _ => (x, oy + v[0]),
                };
                self.path.line_to(self.at.0, self.at.1);
            }
            b'C' | b'S' => {
                let (a, b, c) = if up == b'C' { (pair(0), pair(2), pair(4)) } else { (mirrored(true), pair(0), pair(2)) };
                self.path.cubic_to(a.0, a.1, b.0, b.1, c.0, c.1);
                ctrl = Some((b.0, b.1, true));
                self.at = c;
            }
            b'Q' | b'T' => {
                let (a, c) = if up == b'Q' { (pair(0), pair(2)) } else { (mirrored(false), pair(0)) };
                self.path.quad_to(a.0, a.1, c.0, c.1);
                ctrl = Some((a.0, a.1, false));
                self.at = c;
            }
            b'A' => {
                let to = pair(5);
                let before = self.path.verbs.len();
                arc(&mut self.path, (x, y), (v[0], v[1]), v[2], v[3] != 0.0, v[4] != 0.0, to);
                joints.extend(before..self.path.verbs.len().saturating_sub(1));
                self.at = to;
            }
            b'Z' => {
                self.path.close();
                self.at = self.start;
                self.open = false;
            }
            _ => return false,
        }
        self.ctrl = ctrl;
        true
    }
}

/// Arco eliptico con la parametrizacion por extremos de SVG, como curvas cubicas.
fn arc(p: &mut Path, from: (f32, f32), r: (f32, f32), rot: f32, large: bool, sweep: bool, to: (f32, f32)) {
    let (mut rx, mut ry) = (f64::from(r.0.abs()), f64::from(r.1.abs()));
    if from == to {
        return;
    }
    if rx < 1e-9 || ry < 1e-9 {
        p.line_to(to.0, to.1);
        return;
    }
    let (x1, y1, x2, y2) = (f64::from(from.0), f64::from(from.1), f64::from(to.0), f64::from(to.1));
    let (sin, cos) = f64::from(rot).to_radians().sin_cos();
    let (dx, dy) = ((x1 - x2) / 2.0, (y1 - y2) / 2.0);
    let (xp, yp) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    let l = (xp / rx).powi(2) + (yp / ry).powi(2);
    if l > 1.0 {
        rx *= l.sqrt();
        ry *= l.sqrt();
    }
    let den = (rx * yp).powi(2) + (ry * xp).powi(2);
    let mut k = (((rx * ry).powi(2) - den).max(0.0) / den).sqrt();
    if large == sweep {
        k = -k;
    }
    let (cxp, cyp) = (k * rx * yp / ry, -k * ry * xp / rx);
    let (cx, cy) = (cos * cxp - sin * cyp + (x1 + x2) / 2.0, sin * cxp + cos * cyp + (y1 + y2) / 2.0);
    let a0 = ((yp - cyp) / ry).atan2((xp - cxp) / rx);
    let a1 = ((-yp - cyp) / ry).atan2((-xp - cxp) / rx);
    let mut da = a1 - a0;
    if sweep && da < 0.0 {
        da += std::f64::consts::TAU;
    } else if !sweep && da > 0.0 {
        da -= std::f64::consts::TAU;
    }
    if !da.is_finite() {
        p.line_to(to.0, to.1);
        return;
    }
    let n = (da.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0);
    let step = da / n;
    let h = 4.0 / 3.0 * (step / 4.0).tan();
    let at = |a: f64, d: f64| {
        // Punto a `a` mas `d` veces la tangente.
        let (s, c) = a.sin_cos();
        let (u, v) = (rx * (c - d * s), ry * (s + d * c));
        ((cos * u - sin * v + cx) as f32, (sin * u + cos * v + cy) as f32)
    };
    for i in 0..n as u32 {
        let a = a0 + step * f64::from(i);
        let (c1, c2) = (at(a, h), at(a + step, -h));
        let e = if f64::from(i) + 1.0 >= n { to } else { at(a + step, 0.0) };
        p.cubic_to(c1.0, c1.1, c2.0, c2.1, e.0, e.1);
    }
}

/// Atributo `transform`.
pub(crate) fn parse_transform(s: &str) -> Transform {
    let mut t = Transform::IDENTITY;
    let mut rest = s;
    while let Some(open) = rest.find('(') {
        let name = rest[..open].trim_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        let Some(close) = rest[open..].find(')') else { break };
        let mut n = Numbers::new(&rest[open + 1..open + close]);
        let mut v = Vec::new();
        while let Some(x) = n.number() {
            v.push(x);
            if v.len() > 6 {
                break;
            }
        }
        rest = &rest[open + close + 1..];
        let g = |i: usize| v.get(i).copied();
        let m = match (name, v.len()) {
            ("matrix", 6) => Transform::new(v[0], v[1], v[2], v[3], v[4], v[5]),
            ("translate", 1..) => Transform::translate(v[0], g(1).unwrap_or(0.0)),
            ("scale", 1..) => Transform::scale(v[0], g(1).unwrap_or(v[0])),
            ("rotate", 1..) => {
                let (cx, cy) = (g(1).unwrap_or(0.0), g(2).unwrap_or(0.0));
                Transform::translate(cx, cy).pre(&Transform::rotate(v[0].to_radians())).pre(&Transform::translate(-cx, -cy))
            }
            ("skewX", 1..) => Transform::new(1.0, 0.0, v[0].to_radians().tan(), 1.0, 0.0, 0.0),
            ("skewY", 1..) => Transform::new(1.0, v[0].to_radians().tan(), 0.0, 1.0, 0.0, 0.0),
            _ => break,
        };
        t = t.pre(&m);
    }
    if t.is_finite() { t } else { Transform::IDENTITY }
}

/// Copia transformada de un trazado.
pub(crate) fn transformed(p: &Path, t: &Transform) -> Path {
    Path { verbs: p.verbs.clone(), points: p.points.iter().map(|q| t.apply(*q)).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(d: &str) -> (f32, f32, f32, f32) {
        let b = parse_path(d).bounds();
        (b.x, b.y, b.right(), b.bottom())
    }

    #[test]
    fn compact_syntax() {
        assert_eq!(bounds("M10-5.5.5 4z"), (0.5, -5.5, 10.0, 4.0));
        assert_eq!(bounds("m1 1 2 0 0 2h-2z"), (1.0, 1.0, 3.0, 3.0));
        assert_eq!(bounds("M0 0L1e1 1E1"), (0.0, 0.0, 10.0, 10.0));
        // Los indicadores del arco pueden ir pegados.
        let b = bounds("M0 5a5 5 0 1010 0a5 5 0 10-10 0");
        assert!(b.0 > -1.0 && b.2 < 11.0 && b.3 > 9.0, "{b:?}");
    }

    #[test]
    fn data_without_text() {
        // Lo mismo que leer el texto, con todas las ordenes, relativas y absolutas.
        let d = "m1 2 l3 4 5 6 h-2 v3 c1 1 2 2 3 3 s4 4 5 5 q1 0 2 2 t3 3 a5 4 30 1 0 6 6 z l1 1 M2.5-3 H1 V2 A0 1 0 0 1 4 4 Z";
        let data = PathData::from_data(d).unwrap();
        assert_eq!(from_data(&data), parse_path(d));
        // Sin redondeos por el camino.
        let fine = PathData::from_data("M 0.1234567 1234567.8 L 0.00001234567 1").unwrap();
        let p = from_data(&fine);
        assert_eq!((p.points[0].x, p.points[0].y, p.points[1].x), (0.123_456_7, 1_234_567.8, 0.000_012_345_67));
        assert!(from_data(&PathData::None).is_empty());
        // Un numero no finito para el trazado en su orden, como al leer el texto.
        for bad in [f32::NAN, f32::INFINITY] {
            let PathData::Path(list) = PathData::from_data("M0 0 L10 0 L10 10 L0 10").unwrap() else { unreachable!() };
            let mut list = list.to_vec();
            list[2].args[1] = bad;
            assert_eq!(from_data(&PathData::Path(list.into())), parse_path("M0 0 L10 0"));
        }
    }

    #[test]
    fn errors_keep_prefix() {
        assert_eq!(bounds("M0 0 L5 5 L x"), (0.0, 0.0, 5.0, 5.0));
        assert!(parse_path("L5 5").is_empty());
        assert!(parse_path("").is_empty());
        parse_path("M0 0A1 1 0 0 0 NaN");
    }

    #[test]
    fn transforms() {
        let t = parse_transform("translate(10, 20) scale(2)");
        assert_eq!(t.apply_xy(1.0, 1.0), (12.0, 22.0));
        let r = parse_transform("rotate(90 5 5)").apply_xy(5.0, 0.0);
        assert!((r.0 - 10.0).abs() < 1e-4 && (r.1 - 5.0).abs() < 1e-4);
        assert!(parse_transform("scale(").is_identity());
    }
}
