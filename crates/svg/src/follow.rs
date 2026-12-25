//! El trazado que sigue un `<textPath>`: donde cae cada distancia y con que inclinacion, medido
//! como en Chrome (los saltos entre subtrazados no cuentan).

use super::path::{parse_path, transformed};
use super::{Renderer, length};
use rsm_dom::{Namespace, NodeId};
use rsm_gfx::path::Verb;
use rsm_gfx::{Path, Point};

/// Segmentos de un trazado seguido como maximo.
pub(super) const MAX_SEGMENTS: usize = 1 << 14;
/// Cuanto se pueden apartar de la curva: en pixeles de lo que se pinta y en cuadratines de la
/// letra, lo que sea menos.
const TOLERANCE_PX: f32 = 0.25;
const TOLERANCE_EM: f32 = 1.0 / 1024.0;

pub(super) struct Follow {
    /// Los segmentos, con la distancia en que acaba cada uno.
    segments: Vec<(Point, Point, f32)>,
    /// Donde empieza el texto (`startOffset`).
    pub start: f32,
}

impl Follow {
    pub fn segments(&self) -> usize {
        self.segments.len()
    }

    pub fn length(&self) -> f32 {
        self.segments.last().map_or(0.0, |s| s.2)
    }

    /// El punto a `distance` del principio y los radianes de su tangente; nada fuera del trazado.
    pub fn at(&self, distance: f32) -> Option<(Point, f32)> {
        if !(distance >= 0.0 && distance <= self.length()) {
            return None;
        }
        let i = self.segments.partition_point(|s| s.2 < distance);
        let (a, b, end) = *self.segments.get(i)?;
        let span = (b.x - a.x).hypot(b.y - a.y);
        let t = 1.0 - (end - distance) / span;
        Some((Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t), (b.y - a.y).atan2(b.x - a.x)))
    }

    /// Donde acaba: por ahi sigue el texto de despues.
    pub fn end(&self) -> Point {
        self.segments.last().map_or(Point::new(0.0, 0.0), |s| s.1)
    }

    /// Recorre `path`, al reves si se pide, con poligonales que no se apartan de el mas que
    /// `tolerance`.
    fn along(path: &Path, reverse: bool, tolerance: f32) -> Option<Follow> {
        let mut lines = lines(path, tolerance);
        if reverse {
            lines.reverse();
            lines.iter_mut().for_each(|l| l.reverse());
        }
        let mut segments = Vec::new();
        let mut total = 0.0f32;
        for w in lines.iter().flat_map(|l| l.windows(2)) {
            let span = (w[1].x - w[0].x).hypot(w[1].y - w[0].y);
            if span > 0.0 && (total + span).is_finite() && segments.len() < MAX_SEGMENTS {
                total += span;
                segments.push((w[0], w[1], total));
            }
        }
        (!segments.is_empty()).then_some(Follow { segments, start: 0.0 })
    }
}

/// Los trozos en que se parte el tramo `v`, que empieza en `from` (formula de Wang).
fn pieces(v: Verb, from: Point, to: &[Point], tolerance: f32) -> usize {
    let bend = |a: Point, b: Point, c: Point| (a.x - 2.0 * b.x + c.x).hypot(a.y - 2.0 * b.y + c.y);
    let squared = match (v, to) {
        (Verb::Quad, [c, e, ..]) => bend(from, *c, *e) / (4.0 * tolerance),
        (Verb::Cubic, [c, d, e, ..]) => 3.0 * bend(from, *c, *d).max(bend(*c, *d, *e)) / (4.0 * tolerance),
        _ => 1.0,
    };
    (squared.sqrt().ceil() as usize).clamp(1, MAX_SEGMENTS)
}

/// Los tramos de `path`: su orden, donde empieza cada uno y sus puntos.
fn spans(path: &Path) -> impl Iterator<Item = (Verb, Point, &[Point])> {
    let mut used = 0;
    let mut here = Point::new(0.0, 0.0);
    path.verbs.iter().map_while(move |v| {
        let to = path.points.get(used..used + v.points())?;
        used += v.points();
        let from = here;
        here = to.last().copied().unwrap_or(here);
        Some((*v, from, to))
    })
}

/// Los subtrazados de `path` como poligonales, con `MAX_SEGMENTS` segmentos como mucho entre
/// todos: si hacen falta mas, cada curva se parte en proporcionalmente menos.
fn lines(path: &Path, tolerance: f32) -> Vec<Vec<Point>> {
    let wanted = spans(path).map(|(v, from, to)| pieces(v, from, to, tolerance)).fold(0usize, usize::saturating_add);
    let share = (MAX_SEGMENTS as f64 / wanted.max(1) as f64).min(1.0);
    let mut out: Vec<Vec<Point>> = Vec::new();
    let mut total = 0;
    for (v, s, to) in spans(path) {
        if total >= MAX_SEGMENTS {
            break;
        }
        if v == Verb::Move {
            out.push(to.first().copied().into_iter().collect());
            continue;
        }
        if out.is_empty() {
            out.push(vec![s]);
        }
        let Some(line) = out.last_mut() else { break };
        // Tras un cierre se sigue desde el principio del subtrazado, no desde el ultimo punto.
        let s = line.last().copied().unwrap_or(s);
        // El cierre no lleva puntos: vuelve al primero.
        if to.is_empty() {
            if let Some(&first) = line.first() {
                line.push(first);
                total += 1;
            }
            continue;
        }
        let n = ((pieces(v, s, to, tolerance) as f64 * share) as usize).max(1).min(MAX_SEGMENTS - total);
        for k in 1..=n {
            let t = k as f32 / n as f32;
            let u = 1.0 - t;
            line.push(match (v, to) {
                (Verb::Quad, [c, e, ..]) => Point::new(u * u * s.x + 2.0 * u * t * c.x + t * t * e.x, u * u * s.y + 2.0 * u * t * c.y + t * t * e.y),
                (Verb::Cubic, [c, d, e, ..]) => {
                    let (a, b, c2, d2) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    Point::new(a * s.x + b * c.x + c2 * d.x + d2 * e.x, a * s.y + b * c.y + c2 * d.y + d2 * e.y)
                }
                (_, [e, ..]) => *e,
                _ => s,
            });
        }
        total += n;
    }
    out
}

impl Renderer<'_> {
    /// El trazado del `<textPath>` `n`: el de su `path` o el `<path>` que cita.
    pub(super) fn follow(&self, n: NodeId, em: f32) -> Option<Follow> {
        let reverse = self.doc.attr(n, "side") == Some("right");
        // Lo que se estira de las unidades en curso a las del `<svg>`, que es lo que se pinta.
        let h = self.host;
        let stretch = h.a.hypot(h.b).max(h.c.hypot(h.d));
        let tolerance = (TOLERANCE_PX / stretch).min(em * TOLERANCE_EM).max(f32::EPSILON);
        let own = self.doc.attr(n, "path").map(parse_path).and_then(|p| Follow::along(&p, reverse, tolerance));
        // El `pathLength` del citado cambia la unidad de `startOffset`.
        let mut declared = None;
        let mut follow = own.or_else(|| {
            let target = self.href(n)?;
            self.doc.element(target).filter(|e| e.namespace == Namespace::Svg && e.name == *"path")?;
            let state = self.inherited_state(target);
            let path = self.shape(target, &self.state(target, &state))?;
            declared = self.doc.attr(target, "pathLength").and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite() && *v > 0.0);
            Follow::along(&transformed(&path, &self.own_transform(target)), reverse, tolerance)
        })?;
        if let Some(text) = self.doc.attr(n, "startOffset") {
            let (value, total) = (text.trim(), follow.length());
            // Un porcentaje es de lo que mide de verdad; lo demas, de lo que dice medir.
            let scale = if value.ends_with('%') { 1.0 } else { declared.map_or(1.0, |d| total / d) };
            follow.start = length(value, total, em).map_or(0.0, |v| v * scale);
        }
        Some(follow)
    }
}
