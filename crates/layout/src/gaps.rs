//! Rayas de los huecos (css-gaps-1) en multicolumna, rejilla y flex. El layout dice por donde va
//! cada una; el grosor, el estilo, el color y lo que se mete cada extremo los pone la pintura
//! ([`Layout::gap_rules`]), que elige por el numero del hueco.

use crate::Layout;
use crate::geom::Rect;
use crate::limits::{MAX_GAP_CELLS, MAX_GAP_SEGMENTS};
use crate::paint::PaintItem;
use sillar_css::Color;
use sillar_css::ComputedStyle;
use sillar_css::values::*;

/// Donde empieza y acaba una pista, una linea flex o un hueco, en su eje.
pub(crate) type Band = (f32, f32);

#[derive(Debug, PartialEq, Clone)]
pub(crate) struct Seg {
    /// El hueco es de los de columnas.
    pub column: bool,
    /// Que numero hace entre los de su eje.
    pub index: u32,
    /// Por donde va: un rectangulo sin grosor, respecto a la caja de borde.
    pub line: Rect,
    /// El hueco que cruza en su inicio y en su fin; `None`, el borde del contenedor.
    pub cross: [Option<Crossing>; 2],
    /// En ese extremo toca otra raya pintada (`junction`); si no, es un remate (`cap`).
    pub junction: [bool; 2],
    /// El inicio esta a la derecha o abajo.
    pub flip: bool,
}

/// El hueco que cruza una raya en uno de sus extremos.
#[derive(Debug, PartialEq, Clone, Copy)]
pub(crate) struct Crossing {
    /// Lo que mide.
    pub width: f32,
    /// Que numero hace entre los de su eje.
    pub index: u32,
}

#[derive(Debug, PartialEq, Clone, Default)]
pub(crate) struct Gaps {
    /// Huecos de columnas y de filas.
    pub count: [usize; 2],
    pub segs: Vec<Seg>,
}

/// Que ejes tienen alguna raya que pintar (columnas, filas). Sin ninguna no se calcula nada.
pub(crate) fn wanted(st: &ComputedStyle) -> [bool; 2] {
    let seen = |s: &BorderStyle| !matches!(s, BorderStyle::None | BorderStyle::Hidden);
    [st.rare_box.column_rule_style.any(seen), st.rare_box.row_rule_style.any(seen)]
}

/// Una raya por hueco de columnas de texto, de arriba abajo.
pub(crate) fn columns(xs: impl Iterator<Item = f32>, top: f32, height: f32) -> Gaps {
    let seg = |(i, x): (usize, f32)| Seg {
        column: true,
        index: i as u32,
        line: Rect::new(x, top, 0.0, height),
        cross: [None, None],
        junction: [false; 2],
        flip: false,
    };
    let segs: Vec<Seg> = xs.enumerate().map(seg).collect();
    Gaps { count: [segs.len(), 0], segs }
}

/// Cuantas areas cubren cada casilla: sumas en dos dimensiones, para no recorrerlas una a una.
struct Marks {
    w: usize,
    v: Vec<i32>,
}

impl Marks {
    fn new(w: usize, h: usize, areas: impl Iterator<Item = (Band2, Band2)>) -> Self {
        let mut v = vec![0i32; (w + 1) * (h + 1)];
        for ((x0, x1), (y0, y1)) in areas {
            let (x0, x1, y0, y1) = (x0.min(w), x1.min(w), y0.min(h), y1.min(h));
            if x0 < x1 && y0 < y1 {
                for (x, y, d) in [(x0, y0, 1), (x1, y0, -1), (x0, y1, -1), (x1, y1, 1)] {
                    v[y * (w + 1) + x] += d;
                }
            }
        }
        for y in 0..=h {
            for x in 0..=w {
                let at = y * (w + 1) + x;
                if x > 0 {
                    v[at] += v[at - 1];
                }
                if y > 0 {
                    v[at] += v[at - w - 1] - if x > 0 { v[at - w - 2] } else { 0 };
                }
            }
        }
        Self { w: w + 1, v }
    }

    fn get(&self, x: usize, y: usize) -> bool {
        self.v[y * self.w + x] > 0
    }
}

/// Pistas que ocupa un elemento en un eje: la primera y la siguiente a la ultima.
type Band2 = (usize, usize);

/// Donde se cortan las rayas de un eje y en que tramos se ven.
type Rules = (RuleBreak, RuleVisibility);

/// Un eje de una rejilla: los huecos entre las pistas `along`, cortados contra las `across`.
/// Los elementos van como (pistas en `along`, pistas en `across`); `other` son las reglas del
/// otro eje, para saber si sus rayas llegan a cada cruce.
fn grid_axis(column: bool, along: &[Band], across: &[Band], items: &[(Band2, Band2)], rule: Rules, other: Rules, out: &mut Vec<Seg>) {
    let (n, m) = (along.len(), across.len());
    if n < 2 || m == 0 {
        return;
    }
    let (mut breaks, mut visibility) = rule;
    // Una rejilla enorme lleva las rayas enteras.
    if n.saturating_mul(m) > MAX_GAP_CELLS {
        (breaks, visibility) = (RuleBreak::None, RuleVisibility::All);
    }
    let seen = |v: RuleVisibility, a: bool, b: bool| match v {
        RuleVisibility::Normal | RuleVisibility::All => true,
        RuleVisibility::Around => a || b,
        RuleVisibility::Between => a && b,
    };
    let plain = breaks == RuleBreak::None && matches!(visibility, RuleVisibility::Normal | RuleVisibility::All);
    let marks = (!plain).then(|| {
        // Ocupadas; huecos que un elemento cruza; y huecos del otro eje que cruza en cada pista.
        let held = Marks::new(n, m, items.iter().copied());
        let blocked = Marks::new(n, m, items.iter().map(|&((a0, a1), b)| ((a0, a1.saturating_sub(1)), b)));
        let spanned = Marks::new(n, m, items.iter().map(|&(a, (b0, b1))| (a, (b0, b1.saturating_sub(1)))));
        (held, blocked, spanned)
    });
    for i in 0..n - 1 {
        let at = (along[i].1 + along[i + 1].0) / 2.0;
        // El tramo de este hueco junto a la pista `r`.
        let shown = |r: usize| {
            let Some((held, blocked, _)) = &marks else { return true };
            (breaks == RuleBreak::None || !blocked.get(i, r)) && seen(visibility, held.get(i, r), held.get(i + 1, r))
        };
        // Llega al cruce `c`, a un lado u otro de este hueco, una raya pintada del otro eje.
        let crossed = |c: usize| {
            let Some((held, _, spanned)) = &marks else { return true };
            [i, i + 1].into_iter().any(|t| (other.0 == RuleBreak::None || !spanned.get(t, c)) && seen(other.1, held.get(t, c), held.get(t, c + 1)))
        };
        // En `intersection` solo sigue donde a los dos lados hay un elemento que cruza.
        let joins = |r: usize| breaks != RuleBreak::Intersection || marks.as_ref().is_some_and(|(_, _, s)| s.get(i, r) && s.get(i + 1, r));
        let cross = |r: usize| (r > 0 && r < m).then(|| Crossing { width: across[r].0 - across[r - 1].1, index: r as u32 - 1 });
        if plain {
            // Entera, sin recorrer las pistas que cruza.
            if out.len() < MAX_GAP_SEGMENTS {
                let (a, b) = (across[0].0, across[m - 1].1);
                let line = if column { Rect::new(at, a, 0.0, b - a) } else { Rect::new(a, at, b - a, 0.0) };
                out.push(Seg { column, index: i as u32, line, cross: [None, None], junction: [false; 2], flip: false });
            }
            continue;
        }
        let mut from = None;
        for r in 0..m {
            if !shown(r) {
                continue;
            }
            let start = *from.get_or_insert(r);
            if r + 1 < m && shown(r + 1) && joins(r) {
                continue;
            }
            from = None;
            if out.len() >= MAX_GAP_SEGMENTS {
                return;
            }
            let (a, b) = (across[start].0, across[r].1);
            let line = if column { Rect::new(at, a, 0.0, b - a) } else { Rect::new(a, at, b - a, 0.0) };
            let junction = [start > 0 && (shown(start - 1) || crossed(start - 1)), r + 1 < m && (shown(r + 1) || crossed(r))];
            out.push(Seg { column, index: i as u32, line, cross: [cross(start), cross(r + 1)], junction, flip: false });
        }
    }
}

/// Las de una rejilla. `tracks` son las pistas de columnas y de filas (`None`, plegada), desde
/// la esquina del contenido; `areas`, lo que ocupa cada elemento (filas y columnas). Con `rtl`
/// las columnas van desde la derecha de `width`.
pub(crate) fn grid(
    st: &ComputedStyle,
    tracks: [&[Option<Band>]; 2],
    areas: impl Iterator<Item = (usize, usize, usize, usize)>,
    origin: (f32, f32),
    width: f32,
    rtl: bool,
) -> Box<Gaps> {
    let want = wanted(st);
    // Las plegadas no cuentan: se numeran las demas.
    let [(cols, col_at), (rows, row_at)] = tracks.map(|t| {
        let mut at = Vec::with_capacity(t.len() + 1);
        let mut bands = Vec::with_capacity(t.len());
        for band in t {
            at.push(bands.len());
            bands.extend(*band);
        }
        at.push(bands.len());
        (bands, at)
    });
    let pick = |at: &[usize], i: usize| at.get(i).copied().unwrap_or(0);
    let items: Vec<(Band2, Band2)> = areas.map(|(r0, r1, c0, c1)| ((pick(&col_at, c0), pick(&col_at, c1)), (pick(&row_at, r0), pick(&row_at, r1)))).collect();
    let mut gaps = Gaps { count: [cols.len().saturating_sub(1), rows.len().saturating_sub(1)], segs: Vec::new() };
    let rare = &st.rare_box;
    let column_rules = (rare.column_rule_break, rare.column_rule_visibility_items);
    let row_rules = (rare.row_rule_break, rare.row_rule_visibility_items);
    if want[0] {
        grid_axis(true, &cols, &rows, &items, column_rules, row_rules, &mut gaps.segs);
    }
    if want[1] {
        let turned: Vec<(Band2, Band2)> = items.iter().map(|&(c, r)| (r, c)).collect();
        grid_axis(false, &rows, &cols, &turned, row_rules, column_rules, &mut gaps.segs);
    }
    for s in &mut gaps.segs {
        if rtl {
            s.line.x = width - s.line.x - s.line.w;
            s.flip = !s.column;
        }
        s.line = s.line.shift(origin.0, origin.1);
    }
    Box::new(gaps)
}

/// Una linea flex: lo que ocupa en el eje transversal y los huecos entre sus elementos en el
/// principal, medido todo desde el inicio de cada eje.
pub(crate) struct FlexLine {
    pub cross: Band,
    pub gaps: Vec<Band>,
}

/// Como estan puestos los ejes de un contenedor flex.
pub(crate) struct FlexAxes {
    pub row: bool,
    pub main_reverse: bool,
    pub cross_reverse: bool,
    /// Lo que mide el contenido en cada eje.
    pub main: f32,
    pub cross: f32,
    pub origin: (f32, f32),
}

impl FlexAxes {
    /// Una raya en `at`, de `a` a `b` en el otro eje. `along`: va a lo largo del eje principal
    /// (la de un hueco entre lineas); si no, a lo largo del transversal.
    fn seg(&self, along: bool, index: usize, at: f32, (a, b): Band, cross: [Option<Crossing>; 2]) -> Seg {
        let (at_size, size, mirrored, flip) =
            if along { (self.cross, self.main, self.cross_reverse, self.main_reverse) } else { (self.main, self.cross, self.main_reverse, self.cross_reverse) };
        let at = if mirrored { at_size - at } else { at };
        let a_ = if flip { size - b } else { a };
        let line = if along == self.row { Rect::new(a_, at, b - a, 0.0) } else { Rect::new(at, a_, 0.0, b - a) };
        // Son de columnas las de entre elementos en una fila y las de entre lineas en una columna.
        // En flex los huecos que se cruzan pintan siempre: en un cruce hay union.
        let junction = cross.map(|c| c.is_some());
        Seg { column: along != self.row, index: index as u32, line: line.shift(self.origin.0, self.origin.1), cross, junction, flip }
    }
}

/// Las de un contenedor flex: entre los elementos de cada linea y entre las lineas.
pub(crate) fn flex(st: &ComputedStyle, ax: &FlexAxes, lines: &[FlexLine]) -> Option<Box<Gaps>> {
    let want = wanted(st);
    if want == [false, false] {
        return None;
    }
    let (main_axis, cross_axis) = if ax.row { (0, 1) } else { (1, 0) };
    let mut gaps = Gaps::default();
    gaps.count[main_axis] = lines.iter().map(|l| l.gaps.len()).sum();
    gaps.count[cross_axis] = lines.len().saturating_sub(1);
    let between = |n: usize| (n > 0 && n < lines.len()).then(|| Crossing { width: lines[n].cross.0 - lines[n - 1].cross.1, index: n as u32 - 1 });
    if want[main_axis] {
        let mut index = 0;
        for (n, line) in lines.iter().enumerate() {
            for g in line.gaps.iter().take(MAX_GAP_SEGMENTS.saturating_sub(gaps.segs.len())) {
                gaps.segs.push(ax.seg(false, index, (g.0 + g.1) / 2.0, line.cross, [between(n), between(n + 1)]));
                index += 1;
            }
        }
    }
    if want[cross_axis] {
        let breaks = if ax.row { st.rare_box.row_rule_break } else { st.rare_box.column_rule_break };
        // Los huecos de las lineas anteriores, contados al paso: pueden ser miles de lineas.
        let mut first = 0;
        for (n, pair) in lines.windows(2).enumerate() {
            let at = (pair[0].cross.1 + pair[1].cross.0) / 2.0;
            // En `intersection` se corta donde llega un hueco de la linea de un lado o del otro.
            // Cada corte lleva el numero del primero de sus huecos.
            let mut cuts: Vec<(Band, u32)> = Vec::new();
            if breaks == RuleBreak::Intersection {
                let both = pair[0].gaps.iter().chain(&pair[1].gaps);
                cuts = both.enumerate().map(|(k, g)| (*g, (first + k) as u32)).collect();
                cuts.sort_by(|a, b| a.0.0.total_cmp(&b.0.0));
                // Los de un lado y otro que se solapan forman un solo cruce.
                cuts.dedup_by(|next, last| {
                    let joined = next.0.0 <= last.0.1;
                    if joined {
                        last.0.1 = last.0.1.max(next.0.1);
                    }
                    joined
                });
            }
            first += pair[0].gaps.len();
            let (mut from, mut before) = (0.0f32, None);
            for ((g0, g1), k) in cuts.into_iter().chain([((ax.main, ax.main), 0)]) {
                let after = (g0 < ax.main).then_some(Crossing { width: g1 - g0, index: k });
                if g0 > from && gaps.segs.len() < MAX_GAP_SEGMENTS {
                    gaps.segs.push(ax.seg(true, n, at, (from, g0), [before, after]));
                }
                if g1 >= from {
                    (from, before) = (g1, after);
                }
            }
        }
    }
    Some(Box::new(gaps))
}

/// Un trozo de raya ya con su grosor y su color.
pub struct GapRule {
    pub rect: Rect,
    /// Va de arriba abajo: su grosor es el ancho.
    pub upright: bool,
    pub style: BorderStyle,
    pub color: Color,
}

impl Layout {
    /// Los rectangulos de [`Layout::gap_rules`].
    pub fn column_rules(&self, i: &PaintItem) -> Vec<Rect> {
        self.gap_rules(i).into_iter().map(|r| r.rect).collect()
    }

    /// Las rayas de los huecos de un elemento [`crate::PaintKind::ColumnRules`], en el orden en que
    /// se pintan.
    pub fn gap_rules(&self, i: &PaintItem) -> Vec<GapRule> {
        let Some((st, gaps, scroll)) = self.gaps_of(i) else {
            return Vec::new();
        };
        let rare = &st.rare_box;
        let columns = (&rare.column_rule_width, &rare.column_rule_style, &rare.column_rule_color);
        let columns = (
            columns,
            [&rare.column_rule_inset_cap_start, &rare.column_rule_inset_cap_end],
            [&rare.column_rule_inset_junction_start, &rare.column_rule_inset_junction_end],
        );
        let rows = (&rare.row_rule_width, &rare.row_rule_style, &rare.row_rule_color);
        let rows =
            (rows, [&rare.row_rule_inset_cap_start, &rare.row_rule_inset_cap_end], [&rare.row_rule_inset_junction_start, &rare.row_rule_inset_junction_end]);
        // Los valores de cada hueco, columnas y filas.
        let n = [gaps.count[0], gaps.count[1]];
        let widths = [columns.0.0.expand(n[0]), rows.0.0.expand(n[1])];
        let styles = [columns.0.1.expand(n[0]), rows.0.1.expand(n[1])];
        let seen = |style: &BorderStyle| !matches!(style, BorderStyle::None | BorderStyle::Hidden);
        // Lo que mide la raya del hueco que se cruza, si se pinta.
        let crossing = |axis: usize, k: usize| styles[axis].get(k).filter(|s| seen(s)).and_then(|_| widths[axis].get(k)).map_or(0.0, |w| w.0);
        // La de encima se pinta al final.
        let axes = match rare.rule_overlap {
            RuleOverlap::RowOverColumn => [(0, columns), (1, rows)],
            RuleOverlap::ColumnOverRow => [(1, rows), (0, columns)],
        };
        let mut out = Vec::new();
        for (axis, ((_, _, color), cap, junction)) in axes {
            let color = color.expand(n[axis]);
            for s in gaps.segs.iter().filter(|s| s.column == (axis == 0)) {
                let k = s.index as usize;
                let (Some(w), Some(style), Some(color)) = (widths[axis].get(k), styles[axis].get(k), color.get(k)) else { continue };
                let w = w.0;
                if !seen(style) || w <= 0.0 {
                    continue;
                }
                let inset = |end: usize| {
                    let side = if s.junction[end] { junction[end] } else { cap[end] };
                    let across = s.cross[end];
                    match side.get() {
                        Some(v) => v.resolve(across.map_or(0.0, |c| c.width)),
                        // `overlap-join`: hasta el otro lado de la raya que cruza.
                        None => match across.filter(|_| s.junction[end]) {
                            Some(c) => -(c.width + crossing(1 - axis, c.index as usize)) / 2.0,
                            None => 0.0,
                        },
                    }
                };
                let (mut near, mut far) = (inset(0), inset(1));
                if s.flip {
                    (near, far) = (far, near);
                }
                let (l, upright) = (s.line, s.line.w == 0.0);
                let rect =
                    if upright { Rect::new(l.x - w / 2.0, l.y + near, w, l.h - near - far) } else { Rect::new(l.x + near, l.y - w / 2.0, l.w - near - far, w) };
                if rect.w > 0.0 && rect.h > 0.0 {
                    out.push(GapRule { rect: rect.shift(i.rect.x - scroll.0, i.rect.y - scroll.1), upright, style: *style, color: color.clone() });
                }
            }
        }
        out
    }
}

impl Gaps {
    /// Al pasar de un eje al otro en escritura vertical: `map` mueve cada rectangulo.
    pub(crate) fn turned(&self, map: impl Fn(Rect) -> Rect, forward: bool) -> Self {
        let seg = |s: &Seg| {
            // El eje que queda al reves empieza por el otro extremo.
            let along_x = s.line.w != 0.0;
            Seg { line: map(s.line), flip: s.flip != (along_x != forward), ..s.clone() }
        };
        Self { count: self.count, segs: self.segs.iter().map(seg).collect() }
    }
}
