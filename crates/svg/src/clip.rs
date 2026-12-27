//! `<clipPath>`: de quien lo usa solo queda lo que cae en la union de sus hijos, cada uno con su
//! `clip-rule` y su propio `clip-path`, y dentro del `clip-path` del `<clipPath>`.

use super::hit::inside;
use super::path::transformed;
use super::props::reference_id;
use super::{Hidden, Ids, MAX_DEPTH, Renderer, State};
use crate::limits::MAX_SVG_OUTLINE_POINTS;
use sillar_css::{StyleEngine, values::Display};
use sillar_dom::{Document, Namespace, NodeId};
use sillar_gfx::{BlendMode, Builder, Color, FillRule, Paint, Path, Point, Rect, Transform};
use sillar_text::TextShaper;

/// Hijos que se miran como mucho para un recorte, den o no pieza, contando los de los recortes
/// que lleve dentro.
const MAX_VISITS: usize = 4096;
/// Piezas que se comparan entre si para juntarlas en un solo trazado.
const MAX_JOINED: usize = 64;

/// Lo que un `<clipPath>` deja ver.
pub struct Clip {
    pieces: Vec<Piece>,
    within: Option<Box<Clip>>,
}

struct Piece {
    path: Path,
    rule: FillRule,
    /// De un texto, las celdas de sus letras, que son lo que cuenta al apuntarle.
    cells: Option<Path>,
    within: Option<Box<Clip>>,
}

/// El `<clipPath>` `id` sobre la caja HTML de `node`, que mide `size`, en px desde su esquina.
/// `None` si `id` no nombra un `<clipPath>`: entonces no se recorta.
pub fn html_clip(doc: &Document, styles: Option<(&StyleEngine, &Hidden)>, shaper: &TextShaper, (node, id): (NodeId, &str), (w, h): (f32, f32)) -> Option<Clip> {
    let mut r = Renderer::detached(doc, styles, shaper, (w, h));
    r.ids = Ids::around(doc, node);
    r.clip_of(id, &|| Some(Rect::new(0.0, 0.0, w, h)), &mut Vec::new(), &mut { MAX_VISITS })
}

impl Clip {
    /// El recorte como trazados que cortar uno tras otro; `None` si hay que unir piezas que se
    /// pisan o que llevan su propio recorte.
    pub fn paths(&self) -> Option<Vec<(Path, FillRule)>> {
        let mut out = match &*self.pieces {
            [one] => {
                let mut all = vec![(one.path.clone(), one.rule)];
                if let Some(w) = &one.within {
                    all.extend(w.paths()?);
                }
                all
            }
            many => vec![joined(many)?],
        };
        if let Some(w) = &self.within {
            out.extend(w.paths()?);
        }
        Some(out)
    }

    /// Si el punto queda a la vista.
    pub fn contains(&self, p: Point) -> bool {
        self.within.as_ref().is_none_or(|w| w.contains(p))
            && self.pieces.iter().any(|x| inside(x.cells.as_ref().unwrap_or(&x.path), x.rule, p) && x.within.as_ref().is_none_or(|w| w.contains(p)))
    }

    /// Dibuja en opaco lo que deja ver, para usarlo de alfa.
    pub fn draw(&self, out: &mut Builder) {
        let keep = |out: &mut Builder, within: &Clip| {
            out.push_layer(1.0, BlendMode::DestinationIn, Vec::new());
            within.draw(out);
            out.pop_layer();
        };
        out.push_layer(1.0, BlendMode::Normal, Vec::new());
        for x in &self.pieces {
            if x.within.is_some() {
                out.push_layer(1.0, BlendMode::Normal, Vec::new());
            }
            out.fill_path(x.path.clone(), x.rule, Paint::Solid(Color::BLACK));
            if let Some(w) = &x.within {
                keep(out, w);
                out.pop_layer();
            }
        }
        if let Some(w) = &self.within {
            keep(out, w);
        }
        out.pop_layer();
    }

    /// La caja de todo lo que puede dejar ver.
    pub fn bounds(&self) -> Rect {
        self.merged().bounds()
    }

    /// Lleva el recorte a otras coordenadas.
    fn transform(&mut self, t: &Transform) {
        for x in &mut self.pieces {
            x.path = transformed(&x.path, t);
            x.cells = x.cells.take().map(|c| transformed(&c, t));
            if let Some(w) = &mut x.within {
                w.transform(t);
            }
        }
        if let Some(w) = &mut self.within {
            w.transform(t);
        }
    }

    /// Puntos de los trazados que pone en la lista.
    fn points(&self) -> usize {
        let inner = |w: &Option<Box<Clip>>| w.as_ref().map_or(0, |w| w.points());
        self.pieces.iter().map(|x| x.path.points.len() + inner(&x.within)).sum::<usize>() + inner(&self.within)
    }

    /// Todas las piezas en un trazado, sin contar sus recortes.
    fn merged(&self) -> Path {
        let mut out = Path::new();
        for x in &self.pieces {
            out.verbs.extend_from_slice(&x.path.verbs);
            out.points.extend_from_slice(&x.path.points);
        }
        out
    }
}

/// Las piezas como un solo trazado, si da lo mismo que unirlas: sin recortes propios, con la misma
/// regla y sin pisarse.
fn joined(pieces: &[Piece]) -> Option<(Path, FillRule)> {
    if pieces.len() > MAX_JOINED || pieces.iter().any(|x| x.within.is_some()) {
        return None;
    }
    let (mut out, mut rule) = (Path::new(), FillRule::NonZero);
    let mut taken: Vec<Rect> = Vec::new();
    for x in pieces.iter().filter(|x| !x.path.verbs.is_empty()) {
        let b = x.path.bounds();
        let over = |o: &Rect| b.x < o.right() && o.x < b.right() && b.y < o.bottom() && o.y < b.bottom();
        if taken.iter().any(over) || !taken.is_empty() && x.rule != rule {
            return None;
        }
        rule = x.rule;
        taken.push(b);
        out.verbs.extend_from_slice(&x.path.verbs);
        out.points.extend_from_slice(&x.path.points);
    }
    Some((out, rule))
}

impl Renderer<'_> {
    /// Empieza a recortar con `clip`. Devuelve cuantos trazados puso, o `None` si va de alfa.
    pub(super) fn begin_clip(&mut self, clip: &Clip) -> Option<usize> {
        let paths = clip.paths().or_else(|| {
            // Repetido tantas veces que no cabe pieza a pieza, se juntan todas.
            self.outline_points = self.outline_points.saturating_add(clip.points());
            (self.outline_points > MAX_SVG_OUTLINE_POINTS).then(|| vec![(clip.merged(), FillRule::NonZero)])
        });
        let Some(paths) = paths else {
            self.out.push_layer(1.0, BlendMode::Normal, Vec::new());
            return None;
        };
        let n = paths.len();
        for (p, rule) in paths {
            self.out.push_clip_path(p, rule);
        }
        Some(n)
    }

    /// Cierra lo que abrio [`Self::begin_clip`].
    pub(super) fn end_clip(&mut self, clip: &Clip, cut: Option<usize>) {
        if let Some(n) = cut {
            for _ in 0..n {
                self.out.pop_clip();
            }
            return;
        }
        self.out.push_layer(1.0, BlendMode::DestinationIn, Vec::new());
        clip.draw(&mut self.out);
        self.out.pop_layer();
        self.out.pop_layer();
    }

    /// El recorte `url(#id)` de `v` para un elemento cuya caja es `bbox`.
    pub(super) fn clip(&self, v: &str, bbox: &dyn Fn() -> Option<Rect>) -> Option<Clip> {
        self.clip_of(&reference_id(v)?, bbox, &mut Vec::new(), &mut { MAX_VISITS })
    }

    /// `seen` son los `<clipPath>` que se estan recorriendo: el que se cita a si mismo no cuenta.
    fn clip_of(&self, id: &str, bbox: &dyn Fn() -> Option<Rect>, seen: &mut Vec<NodeId>, left: &mut usize) -> Option<Clip> {
        let c = self.ids.get(id)?;
        self.doc.element(c).filter(|e| e.namespace == Namespace::Svg && e.name == *"clipPath")?;
        if seen.contains(&c) || seen.len() >= MAX_DEPTH {
            return None;
        }
        let mut t = self.own_transform(c);
        if self.attr(c, "clipPathUnits").map(str::trim) == Some("objectBoundingBox") {
            let b = bbox()?;
            t = Transform::new(b.w, 0.0, 0.0, b.h, b.x, b.y).pre(&t);
        }
        seen.push(c);
        let within = self.prop(c, "clip-path").and_then(|v| reference_id(&v)).and_then(|id| self.clip_of(&id, bbox, seen, left)).map(Box::new);
        let up = self.state(c, &State::new(Color::BLACK));
        let mut pieces = Vec::new();
        for k in self.doc.children(c) {
            if *left == 0 {
                break;
            }
            *left -= 1;
            pieces.extend(self.piece(k, &t, &up, seen, left));
        }
        seen.pop();
        Some(Clip { pieces, within })
    }

    /// Lo que aporta un hijo de un `<clipPath>`: una forma, un texto o un `<use>` de uno de ellos,
    /// con la transformacion `t` del `<clipPath>`.
    fn piece(&self, k: NodeId, t: &Transform, up: &State, seen: &mut Vec<NodeId>, left: &mut usize) -> Option<Piece> {
        let shown = |n: NodeId| {
            !self.excluded(n)
                && match (self.animated(n, "display"), self.computed(n)) {
                    (None, Some(c)) => c.layout.display != Display::None,
                    _ => self.prop(n, "display").is_none_or(|v| v.trim() != "none"),
                }
        };
        let used = self.doc.element(k)?.name == *"use";
        let mut m = t.pre(&self.own_transform(k));
        let mut s = self.state(k, up);
        let mut n = k;
        if used {
            n = self.href(k)?;
            m = m.pre(&Transform::translate(self.len(k, "x", self.view.0, s.font_size), self.len(k, "y", self.view.1, s.font_size)));
            m = m.pre(&self.own_transform(n));
            s = self.state(n, &s);
        }
        if !s.visible || !shown(k) || !shown(n) {
            return None;
        }
        let (path, cells) = if self.doc.element(n)?.name == *"text" {
            let text = self.layout_text(n, &s);
            (text.outlines(), Some(text.cells(n)))
        } else {
            (self.shape(n, &s)?, None)
        };
        let rule = if s.clip_even_odd && cells.is_none() { FillRule::EvenOdd } else { FillRule::NonZero };
        // El recorte del hijo va en sus coordenadas y sobre su caja.
        let own_box = || Some(path.bounds());
        let within = self.prop(k, "clip-path").and_then(|v| reference_id(&v)).and_then(|id| self.clip_of(&id, &own_box, seen, left));
        let within = within.map(|mut w| {
            w.transform(&m);
            Box::new(w)
        });
        Some(Piece { path: transformed(&path, &m), rule, cells: cells.map(|c| transformed(&c, &m)), within })
    }
}
