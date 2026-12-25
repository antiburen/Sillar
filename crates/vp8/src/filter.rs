//! Filtro de bucle (RFC 6386, seccion 15).

use crate::frame::{Frame, Plane};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Simple,
    /// Filo entre bloques de dentro del macrobloque.
    Inner,
    /// Filo entre macrobloques.
    Macroblock,
}

/// Lo que el filtro necesita de cada macrobloque.
#[derive(Clone, Copy, Default)]
pub(crate) struct MbFilter {
    pub(crate) level: u8,
    pub(crate) inner: bool,
}

/// Lo que es igual en todo el fotograma.
pub(crate) struct Settings {
    pub(crate) sharpness: i32,
    pub(crate) simple: bool,
    pub(crate) key: bool,
}

#[inline]
fn sclip1(v: i32) -> i32 {
    v.clamp(-128, 127)
}
#[inline]
fn sclip2(v: i32) -> i32 {
    v.clamp(-16, 15)
}
#[inline]
fn clip1(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

struct Edge<'a> {
    p: &'a mut [u8],
    pos: usize,
    step: usize,
}

impl Edge<'_> {
    #[inline]
    fn g(&self, k: isize) -> i32 {
        self.p[(self.pos as isize + k * self.step as isize) as usize] as i32
    }
    #[inline]
    fn s(&mut self, k: isize, v: u8) {
        let i = (self.pos as isize + k * self.step as isize) as usize;
        self.p[i] = v;
    }
    fn needs(&self, t: i32) -> bool {
        let (p1, p0, q0, q1) = (self.g(-2), self.g(-1), self.g(0), self.g(1));
        4 * (p0 - q0).abs() + (p1 - q1).abs() <= t
    }
    fn needs2(&self, t: i32, it: i32) -> bool {
        if !self.needs(t) {
            return false;
        }
        let (p3, p2, p1, p0, q0, q1, q2, q3) = (self.g(-4), self.g(-3), self.g(-2), self.g(-1), self.g(0), self.g(1), self.g(2), self.g(3));
        (p3 - p2).abs() <= it && (p2 - p1).abs() <= it && (p1 - p0).abs() <= it && (q3 - q2).abs() <= it && (q2 - q1).abs() <= it && (q1 - q0).abs() <= it
    }
    fn hev(&self, th: i32) -> bool {
        (self.g(-2) - self.g(-1)).abs() > th || (self.g(1) - self.g(0)).abs() > th
    }
    fn do2(&mut self) {
        let (p1, p0, q0, q1) = (self.g(-2), self.g(-1), self.g(0), self.g(1));
        let a = 3 * (q0 - p0) + sclip1(p1 - q1);
        let a1 = sclip2((a + 4) >> 3);
        let a2 = sclip2((a + 3) >> 3);
        self.s(-1, clip1(p0 + a2));
        self.s(0, clip1(q0 - a1));
    }
    fn do4(&mut self) {
        let (p1, p0, q0, q1) = (self.g(-2), self.g(-1), self.g(0), self.g(1));
        let a = 3 * (q0 - p0);
        let a1 = sclip2((a + 4) >> 3);
        let a2 = sclip2((a + 3) >> 3);
        let a3 = (a1 + 1) >> 1;
        self.s(-2, clip1(p1 + a3));
        self.s(-1, clip1(p0 + a2));
        self.s(0, clip1(q0 - a1));
        self.s(1, clip1(q1 - a3));
    }
    fn do6(&mut self) {
        let (p2, p1, p0, q0, q1, q2) = (self.g(-3), self.g(-2), self.g(-1), self.g(0), self.g(1), self.g(2));
        let a = sclip1(3 * (q0 - p0) + sclip1(p1 - q1));
        let a1 = (27 * a + 63) >> 7;
        let a2 = (18 * a + 63) >> 7;
        let a3 = (9 * a + 63) >> 7;
        self.s(-3, clip1(p2 + a3));
        self.s(-2, clip1(p1 + a2));
        self.s(-1, clip1(p0 + a1));
        self.s(0, clip1(q0 - a1));
        self.s(1, clip1(q1 - a2));
        self.s(2, clip1(q2 - a3));
    }
}

/// Filtra una arista de `len` pixeles. `pos` es el primer pixel q0; `along` el paso a lo largo de la
/// arista y `across` el paso perpendicular.
#[allow(clippy::too_many_arguments)]
fn filter_edge(p: &mut [u8], pos: usize, along: usize, across: usize, len: usize, kind: Kind, thresh: i32, ilimit: i32, hev: i32) {
    let t2 = 2 * thresh + 1;
    for i in 0..len {
        let mut e = Edge { p: &mut *p, pos: pos + i * along, step: across };
        match kind {
            Kind::Simple => {
                if e.needs(t2) {
                    e.do2();
                }
            }
            Kind::Inner => {
                if e.needs2(t2, ilimit) {
                    if e.hev(hev) { e.do2() } else { e.do4() }
                }
            }
            Kind::Macroblock => {
                if e.needs2(t2, ilimit) {
                    if e.hev(hev) { e.do2() } else { e.do6() }
                }
            }
        }
    }
}

/// Filtra las primeras `rows` filas de macrobloques; `mbs` va por filas de `mbw`.
pub(crate) fn loop_filter(set: &Settings, mbs: &[MbFilter], mbw: usize, rows: usize, frame: &mut Frame) {
    for my in 0..rows {
        for mx in 0..mbw {
            let Some(m) = mbs.get(my * mbw + mx) else { return };
            let level = m.level as i32;
            if level == 0 {
                continue;
            }
            let mut il = level;
            if set.sharpness > 0 {
                il >>= if set.sharpness > 4 { 2 } else { 1 };
                il = il.min(9 - set.sharpness);
            }
            let il = il.max(1);
            let limit = 2 * level + il;
            let hev = if set.key {
                match level {
                    40.. => 2,
                    15.. => 1,
                    _ => 0,
                }
            } else {
                match level {
                    40.. => 3,
                    20.. => 2,
                    15.. => 1,
                    _ => 0,
                }
            };
            let edges = Edges { left: mx > 0, top: my > 0, inner: m.inner, limit, il, hev };
            if set.simple {
                edges.plane(&mut frame.y, mx, my, 16, Kind::Simple, Kind::Simple);
            } else {
                edges.plane(&mut frame.y, mx, my, 16, Kind::Macroblock, Kind::Inner);
                edges.plane(&mut frame.u, mx, my, 8, Kind::Macroblock, Kind::Inner);
                edges.plane(&mut frame.v, mx, my, 8, Kind::Macroblock, Kind::Inner);
            }
        }
    }
}

struct Edges {
    left: bool,
    top: bool,
    inner: bool,
    limit: i32,
    il: i32,
    hev: i32,
}

impl Edges {
    /// Los filos de un macrobloque de `n` pixeles de lado: el izquierdo, los verticales de dentro,
    /// el de arriba y los horizontales de dentro.
    fn plane(&self, p: &mut Plane, mx: usize, my: usize, n: usize, outer: Kind, inner: Kind) {
        let (at, stride) = (p.at(mx * n, my * n), p.stride);
        let (limit, il, hev) = (self.limit, self.il, self.hev);
        if self.left {
            filter_edge(&mut p.buf, at, stride, 1, n, outer, limit + 4, il, hev);
        }
        if self.inner {
            for k in (4..n).step_by(4) {
                filter_edge(&mut p.buf, at + k, stride, 1, n, inner, limit, il, hev);
            }
        }
        if self.top {
            filter_edge(&mut p.buf, at, 1, stride, n, outer, limit + 4, il, hev);
        }
        if self.inner {
            for k in (4..n).step_by(4) {
                filter_edge(&mut p.buf, at + k * stride, 1, stride, n, inner, limit, il, hev);
            }
        }
    }
}
