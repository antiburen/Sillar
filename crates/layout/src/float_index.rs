//! Los flotados de un contexto de formato indexados por franjas verticales, para cuando las consultas tienen que
//! mirar muchos: sin indice cada una recorre los que llegan por debajo de su altura, y con `n` en una fila
//! colocarlos cuesta `n^2`.

use crate::fragment::FloatBox;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

/// Mientras ninguna consulta mire mas flotados que estos se recorren uno a uno: es mas barato que mantener el
/// indice, tambien con miles apilados, porque el recorrido para pronto.
pub(crate) const SCAN_LIMIT: usize = 64;

/// Una altura como clave ordenada. Sin `-0.0`, que como numero es igual que `0.0`.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Y(f32);

impl Y {
    fn new(v: f32) -> Y {
        Y(v + 0.0)
    }
}

impl Eq for Y {}

impl Ord for Y {
    fn cmp(&self, o: &Y) -> Ordering {
        self.0.total_cmp(&o.0)
    }
}

impl PartialOrd for Y {
    fn partial_cmp(&self, o: &Y) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// Cuanto se meten los flotados de un lado a cada altura: cada clave abre una franja que llega hasta la
/// siguiente, y su valor es el mayor de los flotados que la cubren. De los de la derecha se guarda `-x`, y asi
/// en los dos lados gana el mayor.
#[derive(Default)]
struct Profile {
    spans: BTreeMap<Y, f32>,
    /// Los de alto tan pequeno que se pierde al sumarlo (`y + h == y`): solo cuentan si `y` cae dentro del
    /// intervalo, sin tocar sus extremos.
    points: BTreeMap<Y, f32>,
}

impl Profile {
    fn at(&self, y: Y) -> f32 {
        self.spans.range(..=y).next_back().map_or(f32::NEG_INFINITY, |(_, v)| *v)
    }

    /// Un flotado que se mete `v` entre `from` y `to`.
    fn raise(&mut self, from: Y, to: Y, v: f32) {
        if from >= to {
            let point = self.points.entry(from).or_insert(v);
            *point = point.max(v);
            return;
        }
        let end = self.at(to);
        self.spans.entry(to).or_insert(end);
        let start = self.at(from);
        self.spans.entry(from).or_insert(start);
        for (_, s) in self.spans.range_mut(from..to) {
            *s = s.max(v);
        }
        // Las franjas vecinas que quedan iguales se juntan: un flotado que tapa muchas las deja en una, y cada
        // franja se borra como mucho una vez.
        let mut before = self.spans.range(..from).next_back().map_or(f32::NEG_INFINITY, |(_, v)| *v);
        let same: Vec<Y> = self.spans.range(from..=to).filter_map(|(k, &s)| (std::mem::replace(&mut before, s) == s).then_some(*k)).collect();
        for k in same {
            self.spans.remove(&k);
        }
    }

    /// El mayor valor de las franjas que cortan el intervalo abierto `(a, b)`, con `a < b`.
    fn max(&self, a: Y, b: Y, seen: &mut usize) -> f32 {
        let mut max = self.at(a);
        *seen += 1;
        let inside = (Bound::Excluded(a), Bound::Excluded(b));
        for (_, &v) in self.spans.range(inside).chain(self.points.range(inside)) {
            max = max.max(v);
            *seen += 1;
        }
        max
    }
}

#[derive(Default)]
pub(crate) struct FloatIndex {
    /// Derecha e izquierda.
    sides: [Profile; 2],
    /// Los bordes inferiores de todos, tambien los de alto nulo.
    bottoms: BTreeSet<Y>,
}

impl FloatIndex {
    pub fn new(floats: &[FloatBox]) -> FloatIndex {
        let mut index = FloatIndex::default();
        floats.iter().for_each(|f| index.add(f));
        index
    }

    pub fn add(&mut self, f: &FloatBox) {
        let bottom = f.rect.bottom();
        if bottom.is_nan() {
            return;
        }
        self.bottoms.insert(Y::new(bottom));
        // Los de alto nulo no quitan sitio a nadie.
        if f.rect.h <= 0.0 || f.rect.y.is_nan() {
            return;
        }
        let v = if f.left { f.rect.right() } else { -f.rect.x };
        self.sides[usize::from(f.left)].raise(Y::new(f.rect.y), Y::new(bottom), v);
    }

    /// Lo que dejan de `[l, r]` los flotados que acaban por debajo de `top` y empiezan por encima de `bottom`.
    /// `None` si el intervalo es vacio (coordenadas tan grandes que las holguras se pierden): se recorren.
    pub fn band(&self, top: f32, bottom: f32, l: f32, r: f32, seen: &mut usize) -> Option<(f32, f32)> {
        if top.partial_cmp(&bottom) != Some(Ordering::Less) {
            return None;
        }
        let (a, b) = (Y::new(top), Y::new(bottom));
        let [right, left] = &self.sides;
        Some((l.max(left.max(a, b, seen)), r.min(-right.max(a, b, seen))))
    }

    /// El primer borde inferior por debajo de `y`.
    pub fn next_bottom(&self, y: f32) -> Option<f32> {
        if y.is_nan() {
            return None;
        }
        self.bottoms.range((Bound::Excluded(Y::new(y)), Bound::Unbounded)).next().map(|y| y.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::Bfc;
    use crate::geom::Rect;

    /// Con indice, los huecos y los bordes son los mismos que recorriendo todos los flotados, tambien con
    /// flotados desordenados, anchos negativos de hueco, altos nulos y coordenadas enormes.
    #[test]
    fn indexed_queries_match_a_full_scan() {
        let mut seed = 0x3C6E_F372u32;
        let mut rnd = move |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % n
        };
        let mut indexed = 0;
        for case in 0..300 {
            // Pocas alturas distintas (muchos empates) o muchas; a veces tan abajo que 0.01 se pierde.
            let span = [8, 60, 5000][case % 3];
            let base = if case % 10 == 9 { 1_000_000.0 } else { 0.0 };
            let step = if case % 2 == 0 { 0.5 } else { 0.004 };
            let mut bfc = Bfc::default();
            let mut all: Vec<FloatBox> = Vec::new();
            for i in 0..SCAN_LIMIT + 1 + rnd(200) as usize {
                let y = base + rnd(span) as f32 * step;
                let h = if rnd(8) == 0 { 0.0 } else { rnd(span) as f32 * step };
                let f = FloatBox { rect: Rect::new(rnd(900) as f32 - 100.0, y, rnd(80) as f32, h), left: rnd(2) == 0, shape: None };
                bfc.add(f.clone());
                all.push(f);
                if i < SCAN_LIMIT {
                    continue;
                }
                for _ in 0..8 {
                    // Tambien justo en los bordes de un flotado.
                    let g = all[rnd(all.len() as u32) as usize].rect;
                    let y = [g.y, g.bottom(), g.y - 0.01, g.bottom() - 0.01, base + rnd(span) as f32 * step][rnd(5) as usize];
                    let h = [0.0f32, 0.02, 1.0, 17.0, 400.0][rnd(5) as usize];
                    let below = all.iter().filter(|f| f.rect.bottom() > y + 0.01);
                    let (mut a, mut b) = (0.0f32, 600.0f32);
                    for f in below.clone().filter(|f| f.rect.y < y + h.max(0.02) && f.rect.h > 0.0) {
                        if f.left { a = a.max(f.rect.right()) } else { b = b.min(f.rect.x) }
                    }
                    assert_eq!(bfc.band(y, h, 0.0, 600.0), (a, b), "caso {case}, {i} flotados, y {y}, alto {h}");
                    assert_eq!(bfc.next_edge(y), below.map(|f| f.rect.bottom()).reduce(f32::min), "caso {case}, {i} flotados, y {y}");
                }
            }
            indexed += usize::from(bfc.indexed());
        }
        assert!(indexed > 100, "{indexed}");
    }
}
