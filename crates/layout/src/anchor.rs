//! Anclas (css-anchor-position-1): que caja es el ancla de cada caja anclada, donde esta y en que
//! queda el estilo de esta.
//!
//! No hay pasadas de mas. Un ancla aceptable se coloca antes que la caja que la mira: o va en
//! flujo, o esta fuera de flujo y antes en el arbol. Por eso, al colocar en orden de arbol los
//! fuera de flujo de un bloque contenedor, las anclas de cada uno ya estan puestas, y no puede
//! haber ciclos. Sin anclas no se hace nada de esto.

use crate::engine::{Engine, rtl};
use crate::fragment::*;
use crate::geom::Rect;
use crate::limits::MAX_ANCHOR_STEPS;
use crate::position_try::Flip;
use crate::positioned::AnchorAxis;
use crate::tree::{Anchored, Kind, NONE, Part, flag::*};
use sillar_css::anchor::{AnchorDim, AnchorFn, AnchorKind, AnchorSide, AreaAxis, AreaFlow, AreaKeyword, AreaSpan, PositionAnchor, PositionVisibility};
use sillar_css::position_try::TryTactic;
use sillar_css::values::*;
use sillar_css::{ComputedStyle, LengthPercentage, name_tree, tree_sees};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Lo que se sabe del arbol entero, hecho una vez por pasada y solo si alguna caja se ancla.
#[derive(Default)]
pub(crate) struct Index {
    /// Las cajas con cada nombre y `anchor-scope` (`NONE`, sin el), en orden de arbol.
    names: HashMap<(Rc<str>, u32), Vec<u32>>,
    /// Puesto de cada caja en el arbol, y el de la ultima de su subarbol.
    order: Vec<u32>,
    last: Vec<u32>,
    /// La caja es un ancla.
    anchor: Vec<bool>,
    /// La caja es un ancla o contiene una.
    inside: Vec<bool>,
    /// Algun elemento declara `anchor-scope`.
    scoped: bool,
}

fn add_rect(rects: &mut HashMap<u32, Rect>, b: u32, r: Rect) {
    rects.entry(b).and_modify(|a| *a = a.union(r)).or_insert(r);
}

/// Las anclas en linea de las lineas de `f`, que empieza en (`x`, `y`).
fn line_anchors(rects: &mut HashMap<u32, Rect>, index: &Index, f: &Frag, x: f32, y: f32) {
    for i in f.lines.iter().flat_map(|l| l.items.iter()) {
        if matches!(i.kind, ItemKind::Box { .. }) && index.anchor.get(i.bx as usize) == Some(&true) {
            add_rect(rects, i.bx, i.rect.shift(x, y));
        }
    }
}

/// Las candidatas de un nombre que llegan a un bloque contenedor, segun como llegan.
#[derive(Default)]
struct Candidates {
    /// Por el flujo: valen para cualquiera de sus cajas.
    flow: Vec<u32>,
    /// Dentro de algo fuera de flujo (o mas arriba en la capa superior): el puesto en el arbol de
    /// ese algo, ese algo, su capa y la caja. En orden de arbol.
    out: Vec<(u32, u32, u32, u32)>,
}

/// Lo del bloque contenedor cuyos fuera de flujo se estan colocando.
#[derive(Default)]
pub(crate) struct Around {
    /// Bloque contenedor; `NONE`, el viewport.
    cb: u32,
    /// Caja de borde de cada ancla, respecto al fragmento del bloque contenedor.
    rects: HashMap<u32, Rect>,
    lists: HashMap<(Rc<str>, u32), Rc<Candidates>>,
    /// Hijos del fragmento ya mirados.
    seen: usize,
    /// Sus propias lineas ya miradas.
    lines: bool,
}

impl Around {
    pub fn new(cb: u32) -> Self {
        Self { cb, ..Self::default() }
    }

    pub fn cb(&self) -> u32 {
        self.cb
    }
}

/// El bloque contenedor con los lados de `st` quitados.
pub(crate) fn inset_box(st: &ComputedStyle, area: Rect) -> Rect {
    let l = &st.layout;
    let used = |v: &AutoLength, of: f32| v.resolve(of).unwrap_or(0.0);
    let (top, right) = (used(&l.top, area.h), used(&l.right, area.w));
    let (bottom, left) = (used(&l.bottom, area.h), used(&l.left, area.w));
    Rect::new(area.x + left, area.y + top, area.w - left - right, area.h - top - bottom)
}

/// Como colocar una caja anclada.
pub(crate) struct Plan {
    pub anchored: Anchored,
    pub axes: [AnchorAxis; 2],
}

/// Sin estar fuera de flujo no hay ancla que valga: las funciones quedan en su alternativa.
pub(crate) fn unanchored(st: Rc<ComputedStyle>) -> Rc<ComputedStyle> {
    if matches!(st.layout.position, Position::Absolute | Position::Fixed) || !(has_functions(&st) || centers(&st)) {
        return st;
    }
    let mut t = resolve(&st, |_, _| None);
    if centers(&t) {
        let f = Rc::make_mut(&mut t.flex);
        for a in [&mut f.align_self, &mut f.justify_self] {
            if a.kind == AlignKind::AnchorCenter {
                a.kind = AlignKind::Center;
            }
        }
    }
    Rc::new(t)
}

/// La caja necesita saber de anclas para colocarse, o que se mire si se oculta.
pub(crate) fn uses(st: &ComputedStyle) -> bool {
    let a = &st.anchoring;
    matches!(a.position_anchor, PositionAnchor::Auto | PositionAnchor::Name(_))
        || a.position_area.0.is_some()
        || a.position_visibility.has(PositionVisibility::NO_OVERFLOW)
        || !st.anchoring.position_try_fallbacks.0.is_empty()
        || has_functions(st)
        || centers(st)
}

fn centers(st: &ComputedStyle) -> bool {
    st.flex.align_self.kind == AlignKind::AnchorCenter || st.flex.justify_self.kind == AlignKind::AnchorCenter
}

/// Los margenes y topes computados pueden no ser los que se usan: llevan funciones de ancla o
/// hay alternativas que los cambian.
pub fn depends_on_placement(st: &ComputedStyle) -> bool {
    has_functions(st) || centers(st) || st.anchoring.position_area.0.is_some() || !st.anchoring.position_try_fallbacks.0.is_empty()
}

/// Algun valor de su caja lleva `anchor()` o `anchor-size()`.
pub(crate) fn has_functions(st: &ComputedStyle) -> bool {
    let (l, s) = (&st.layout, &st.surround);
    let auto = |v: &AutoLength| matches!(v, AutoLength::Length(x) if x.has_anchor());
    let size = |v: &Size| matches!(v, Size::Length(x) if x.has_anchor());
    [&l.top, &l.right, &l.bottom, &l.left, &s.margin_top, &s.margin_right, &s.margin_bottom, &s.margin_left].into_iter().any(auto)
        || [&l.width, &l.height, &l.min_width, &l.min_height, &l.max_width, &l.max_height].into_iter().any(size)
}

/// El estilo con cada funcion de ancla resuelta por `f`; la que no se puede resolver y no tiene
/// alternativa deja su propiedad en el valor inicial.
pub(crate) fn resolve(st: &ComputedStyle, mut f: impl FnMut(&AnchorFn, usize) -> Option<f32>) -> ComputedStyle {
    let mut t = st.clone();
    // El numero de propiedad: 0..4 los lados (arriba, derecha, abajo, izquierda), 4..8 los
    // margenes, 8 un ancho y 9 un alto.
    let mut lp = |v: &LengthPercentage, at: usize| v.resolve_anchors(&mut |a| f(a, at));
    let l = Rc::make_mut(&mut t.layout);
    for (at, v) in [&mut l.top, &mut l.right, &mut l.bottom, &mut l.left].into_iter().enumerate() {
        if let AutoLength::Length(x) = v
            && x.has_anchor()
        {
            *v = lp(x, at).map_or(AutoLength::Auto, AutoLength::Length);
        }
    }
    let sizes = [(&mut l.width, Size::Auto, 8), (&mut l.min_width, Size::Auto, 8), (&mut l.max_width, Size::None, 8)];
    let heights = [(&mut l.height, Size::Auto, 9), (&mut l.min_height, Size::Auto, 9), (&mut l.max_height, Size::None, 9)];
    for (v, initial, at) in sizes.into_iter().chain(heights) {
        if let Size::Length(x) = v
            && x.has_anchor()
        {
            *v = lp(x, at).map_or(initial, |x| Size::Length(non_negative(x)));
        }
    }
    let s = Rc::make_mut(&mut t.surround);
    for (at, v) in [&mut s.margin_top, &mut s.margin_right, &mut s.margin_bottom, &mut s.margin_left].into_iter().enumerate() {
        if let AutoLength::Length(x) = v
            && x.has_anchor()
        {
            *v = lp(x, at + 4).map_or(AutoLength::ZERO, AutoLength::Length);
        }
    }
    t
}

fn non_negative(v: LengthPercentage) -> LengthPercentage {
    match v {
        LengthPercentage::Px(x) => LengthPercentage::Px(x.max(0.0)),
        v => v,
    }
}

/// Lo que hace falta para resolver las funciones de una caja.
pub(crate) struct Frame<'a> {
    /// Bloque contenedor, en las coordenadas del fragmento en el que se coloca.
    pub cb: Rect,
    /// El bloque contenedor y la caja van de derecha a izquierda.
    pub cb_rtl: bool,
    pub self_rtl: bool,
    /// El estilo esta girado (escritura vertical): los lados fisicos cambian.
    pub turned: bool,
    /// El ancla que nombra una funcion; `None`, la por defecto.
    pub find: &'a mut dyn FnMut(Option<&str>) -> Option<Rect>,
}

impl Frame<'_> {
    pub fn value(&mut self, a: &AnchorFn, at: usize) -> Option<f32> {
        let r = (self.find)(a.name.as_ref().map(|n| &*n.0))?;
        match a.kind {
            AnchorKind::Size(dim) => {
                if at == usize::MAX {
                    return None;
                }
                let own = matches!(at, 1 | 3 | 5 | 7 | 8);
                let (w, h) = (r.w, r.h);
                // Con el estilo girado, el ancho fisico es el alto de la maqueta.
                let physical = |width: bool| if width != self.turned { w } else { h };
                Some(match dim {
                    None => {
                        if own {
                            w
                        } else {
                            h
                        }
                    }
                    Some(AnchorDim::Width) => physical(true),
                    Some(AnchorDim::Height) => physical(false),
                    Some(AnchorDim::Inline | AnchorDim::SelfInline) => w,
                    Some(AnchorDim::Block | AnchorDim::SelfBlock) => h,
                })
            }
            AnchorKind::Side(side) => self.side(r, side, at),
        }
    }

    /// El valor de la propiedad de lado `at` (0 arriba, 1 derecha, 2 abajo, 3 izquierda) que pone
    /// su borde en el lado `side` de `r`.
    fn side(&self, r: Rect, side: AnchorSide, at: usize) -> Option<f32> {
        if at >= 4 {
            return None;
        }
        use AnchorSide as S;
        let across = matches!(at, 1 | 3);
        let (lo, len, cb_lo, cb_len) = match across {
            true => (r.x, r.w, self.cb.x, self.cb.w),
            false => (r.y, r.h, self.cb.y, self.cb.h),
        };
        let far = matches!(at, 1 | 2);
        let start_far = |rtl: bool| across && rtl;
        // Cuanto del ancla, desde su borde de arriba o de la izquierda.
        let part = |from_far: bool, p: f32| if from_far { 1.0 - p } else { p };
        let p = match side {
            S::Inside => part(far, 0.0),
            S::Outside => part(far, 1.0),
            S::Top | S::Left | S::Bottom | S::Right => {
                // Los nombres fisicos solo valen en su eje; girado, el de la maqueta.
                let side = if self.turned { turned_side(side) } else { side };
                match (side, across) {
                    (S::Left, true) | (S::Top, false) => 0.0,
                    (S::Right, true) | (S::Bottom, false) => 1.0,
                    _ => return None,
                }
            }
            S::Start => part(start_far(self.cb_rtl), 0.0),
            S::End => part(start_far(self.cb_rtl), 1.0),
            S::SelfStart => part(start_far(self.self_rtl), 0.0),
            S::SelfEnd => part(start_far(self.self_rtl), 1.0),
            S::Center => 0.5,
            S::Percent { value, .. } => part(start_far(self.cb_rtl), value / 100.0),
        };
        let edge = lo - cb_lo + len * p;
        Some(if far { cb_len - edge } else { edge })
    }
}

/// En un eje, el hueco de `position-area` entre las cuatro rayas (el bloque contenedor y el
/// ancla) y el lado al que se arrima la caja: -1 al principio, 1 al final, 0 centrada en el ancla.
/// La pista del medio: centrada en la region, no en el ancla.
const CENTER: i8 = 2;

fn track(span: AreaSpan, lines: [f32; 4]) -> (f32, f32, i8) {
    use AreaSpan as S;
    let side = match span {
        S::Start | S::SpanStart => 1,
        S::End | S::SpanEnd => -1,
        S::All => 0,
        S::Center => CENTER,
    };
    let (from, to) = span_lines(span);
    (lines[from], (lines[to] - lines[from]).max(0.0), side)
}

/// Las rayas en las que empieza y acaba.
fn span_lines(span: AreaSpan) -> (usize, usize) {
    use AreaSpan as S;
    match span {
        S::Start => (0, 1),
        S::End => (2, 3),
        S::SpanStart => (0, 2),
        S::SpanEnd => (1, 3),
        S::Center => (1, 2),
        S::All => (0, 3),
    }
}

/// El eje (`true` el horizontal de la maqueta) y las pistas, contadas desde la izquierda o desde
/// arriba, de la palabra de `position-area` numero `at`.
fn physical_track(k: AreaKeyword, at: usize, cb_rtl: bool, self_rtl: bool, turned: bool) -> (bool, AreaSpan) {
    use AreaSpan as S;
    let logical = !matches!(k.flow, AreaFlow::Physical);
    let mirrored = |s| match s {
        S::Start => S::End,
        S::End => S::Start,
        S::SpanStart => S::SpanEnd,
        S::SpanEnd => S::SpanStart,
        s => s,
    };
    // Primero el eje y el sentido fisicos (o logicos, que en la maqueta van ya girados).
    let (across, flip) = match k.axis {
        AreaAxis::X => (!turned, turned && !logical),
        AreaAxis::Y => (turned, false),
        AreaAxis::Block => (false, false),
        AreaAxis::Inline => (true, false),
        AreaAxis::Either => (at == 1, false),
        AreaAxis::Both => (at == 1, false),
    };
    let rtl = across
        && match k.flow {
            AreaFlow::Physical => false,
            AreaFlow::Container => cb_rtl,
            AreaFlow::Own => self_rtl,
        };
    (across, if flip != rtl { mirrored(k.span) } else { k.span })
}

/// El bloque contenedor que deja `position-area`.
struct Region {
    area: Rect,
    /// En cada eje, a que lado se arrima la caja (ver [`track`]); sin region, nada.
    sides: [Option<i8>; 2],
    /// Que lados (arriba, derecha, abajo, izquierda) son del ancla.
    moving: [bool; 4],
}

impl Region {
    fn all(cb: Rect) -> Self {
        Self { area: cb, sides: [None; 2], moving: [false; 4] }
    }
}

fn position_region(st: &ComputedStyle, cb: Rect, a: Rect, cb_rtl: bool, turned: bool, flips: &[Flip]) -> Region {
    let mut region = Region::all(cb);
    let Region { area, sides, moving } = &mut region;
    if let Some((first, second)) = st.anchoring.position_area.0 {
        let self_rtl = rtl(st);
        let lines = |lo: f32, len: f32, a0: f32, a1: f32| [a0.min(lo), a0, a1, a1.max(lo + len)];
        let across = lines(cb.x, cb.w, a.x, a.right());
        let down = lines(cb.y, cb.h, a.y, a.bottom());
        let mut tracks = [None, None];
        // La primera palabra con eje propio decide tambien donde va `center` o `span-all`.
        let mut words = [(first, 0), (second, 1)].map(|(k, at)| (k, physical_track(k, at, cb_rtl, self_rtl, turned)));
        let fixed = |k: AreaKeyword| !matches!(k.axis, AreaAxis::Both);
        for i in 0..2 {
            let other = 1 - i;
            if !fixed(words[i].0) && fixed(words[other].0) {
                words[i].1.0 = !words[other].1.0;
            }
        }
        let mut spans = [None, None];
        for (_, (is_across, span)) in words {
            spans[usize::from(!is_across)] = Some(span);
        }
        crate::position_try::flip_spans(&mut spans, flips, cb_rtl);
        for (i, span) in spans.into_iter().enumerate() {
            let Some(span) = span else { continue };
            let is_across = i == 0;
            tracks[i] = Some(track(span, if is_across { across } else { down }));
            // Las rayas 1 y 2 son los bordes del ancla.
            let (from, to) = span_lines(span);
            let (lo, hi) = if is_across { (3, 1) } else { (0, 2) };
            moving[lo] = matches!(from, 1 | 2);
            moving[hi] = matches!(to, 1 | 2);
        }
        if let [Some(x), Some(y)] = tracks {
            *area = Rect::new(x.0, y.0, x.1, y.1);
            *sides = [Some(x.2), Some(y.2)];
        }
    }
    region
}

/// La alineacion por defecto de la region y `anchor-center`: devuelve lo que el ancla pone en
/// cada eje. En `st`, los lados `auto` pasan a ser cero.
fn align_to(st: &mut ComputedStyle, region: &Region, cb: Rect, a: Rect) -> [AnchorAxis; 2] {
    let (area, sides) = (region.area, region.sides);
    let mut axes = [AnchorAxis::default(), AnchorAxis::default()];
    for (i, axis) in axes.iter_mut().enumerate() {
        let across = i == 0;
        let own = if across { st.flex.justify_self } else { st.flex.align_self };
        let default = sides[i].filter(|_| matches!(own.kind, AlignKind::Auto | AlignKind::Normal));
        let kind = default.map(|side| match (side, across) {
            (0, _) => AlignKind::AnchorCenter,
            (CENTER, _) => AlignKind::Center,
            (s, true) if s < 0 => AlignKind::Left,
            (_, true) => AlignKind::Right,
            (s, false) if s < 0 => AlignKind::Start,
            (_, false) => AlignKind::End,
        });
        if let Some(kind) = kind {
            let f = Rc::make_mut(&mut st.flex);
            *(if across { &mut f.justify_self } else { &mut f.align_self }) = Align { kind, safe: false };
        }
        let centered = kind.unwrap_or(own.kind) == AlignKind::AnchorCenter;
        // Con region, o centrada en el ancla, los lados sin dar son cero.
        if sides[i].is_some() || centered {
            let l = Rc::make_mut(&mut st.layout);
            let pair = if across { [&mut l.left, &mut l.right] } else { [&mut l.top, &mut l.bottom] };
            let mut auto = false;
            for v in pair {
                if *v == AutoLength::Auto {
                    *v = AutoLength::ZERO;
                    auto = true;
                }
            }
            // Con un lado sin dar, los margenes `auto` de ese eje valen cero.
            if auto {
                let s = Rc::make_mut(&mut st.surround);
                let pair = if across { [&mut s.margin_left, &mut s.margin_right] } else { [&mut s.margin_top, &mut s.margin_bottom] };
                for v in pair {
                    if *v == AutoLength::Auto {
                        *v = AutoLength::ZERO;
                    }
                }
            }
        }
        let (start, a_lo, a_len, cb_lo, cb_len) = if across { (area.x, a.x, a.w, cb.x, cb.w) } else { (area.y, a.y, a.h, cb.y, cb.h) };
        if centered {
            axis.center = Some(a_lo + a_len / 2.0 - start);
        }
        if centered || default.is_some() {
            axis.within = Some((cb_lo - start, cb_lo + cb_len - start));
        }
    }
    axes
}

/// El lado de la maqueta que ocupa un lado fisico en una caja girada (`vertical-rl`).
pub(crate) fn turned_side(s: AnchorSide) -> AnchorSide {
    use AnchorSide as S;
    match s {
        S::Right => S::Top,
        S::Bottom => S::Right,
        S::Left => S::Bottom,
        S::Top => S::Left,
        s => s,
    }
}

impl Engine<'_> {
    fn index(&mut self) -> Rc<Index> {
        if let Some(i) = &self.anchors {
            return i.clone();
        }
        let n = self.t.boxes.len();
        let mut index = Index { order: vec![0; n], last: vec![0; n], anchor: vec![false; n], inside: vec![false; n], ..Index::default() };
        // `true`: ya se paso por su subarbol.
        let mut stack: Vec<(u32, bool)> = (self.t.root != NONE).then_some((self.t.root, false)).into_iter().collect();
        let mut at = 0;
        let mut found = Vec::new();
        let mut named = Vec::new();
        let invokers: HashSet<_> = self.t.implicit.values().copied().collect();
        while let Some((b, done)) = stack.pop() {
            if done {
                index.last[b as usize] = at;
                continue;
            }
            at += 1;
            index.order[b as usize] = at;
            let x = self.t.b(b);
            stack.push((b, true));
            stack.extend(x.raw.iter().rev().map(|&c| (c, false)));
            let a = &x.style().anchoring;
            index.scoped |= a.anchor_scope != TimelineScope::None;
            if x.kind == Kind::Text || matches!(x.part, Part::Anonymous | Part::Text) {
                continue;
            }
            for name in a.anchor_name.0.iter() {
                named.push((name.0.clone(), b));
                found.push(b);
            }
            if x.part == Part::Element && x.node.is_some_and(|n| invokers.contains(&n)) {
                found.push(b);
            }
        }
        // En otra vuelta, ya sabiendo si hay algun `anchor-scope` que mirar.
        for (name, b) in named {
            let scope = if index.scoped { self.scope_of(b, &name) } else { NONE };
            index.names.entry((name, scope)).or_default().push(b);
        }
        for b in found {
            index.anchor[b as usize] = true;
            let mut up = vec![b];
            while let Some(b) = up.pop() {
                if b != NONE && !std::mem::replace(&mut index.inside[b as usize], true) {
                    let x = self.t.b(b);
                    up.extend([x.parent, x.host]);
                }
            }
        }
        let index = Rc::new(index);
        self.anchors = Some(index.clone());
        index
    }

    /// La caja que es bloque contenedor de `b`; `NONE`, el viewport.
    fn containing(&self, b: u32) -> u32 {
        let x = self.t.b(b);
        if !x.is(OOF) {
            return x.parent;
        }
        if x.style().top_layer > 0 {
            return NONE;
        }
        let want = if x.style().layout.position == Position::Fixed { CB_FIXED } else { CB_ABS };
        let mut p = x.parent;
        while p != NONE && !self.t.b(p).is(want) {
            p = self.t.b(p).parent;
        }
        p
    }

    fn layer_of(&self, mut b: u32) -> u32 {
        while b != NONE {
            let x = self.t.b(b);
            if x.style().top_layer > 0 {
                return x.style().top_layer;
            }
            b = x.parent;
        }
        0
    }

    /// Cuenta un paso de busqueda; `false` al agotar los de la pasada.
    fn step(&mut self) -> bool {
        self.anchor_steps += 1;
        self.anchor_steps <= MAX_ANCHOR_STEPS
    }

    /// El ultimo elemento de la cadena de bloques contenedores de `a` antes de llegar a `cb`.
    fn reach(&mut self, a: u32, cb: u32) -> Option<u32> {
        let mut at = a;
        loop {
            if !self.step() {
                return None;
            }
            let up = self.containing(at);
            if up == cb {
                return Some(at);
            }
            if up == NONE {
                return None;
            }
            at = up;
        }
    }

    fn candidates(&mut self, around: &mut Around, index: &Index, name: &str, scope: u32) -> Rc<Candidates> {
        let key: (Rc<str>, u32) = (name.into(), scope);
        if let Some(c) = around.lists.get(&key) {
            return c.clone();
        }
        let mut c = Candidates::default();
        let mut list = index.names.get(&key).map_or(&[][..], |v| &v[..]);
        // Solo valen las de dentro del bloque contenedor, que van seguidas.
        if around.cb != NONE {
            let at = |b: &u32| index.order[*b as usize];
            let (from, to) = (at(&around.cb), index.last[around.cb as usize]);
            list = &list[list.partition_point(|b| at(b) < from)..];
            list = &list[..list.partition_point(|b| at(b) <= to)];
        }
        for &a in list {
            let Some(x) = self.reach(a, around.cb) else { continue };
            let layer = self.layer_of(a);
            if self.t.b(x).is(OOF) || layer > 0 {
                c.out.push((index.order[x as usize], x, layer, a));
            } else {
                c.flow.push(a);
            }
        }
        let c = Rc::new(c);
        around.lists.insert(key, c.clone());
        c
    }

    /// El `anchor-scope` mas cercano que abarca `name`, o `NONE`.
    fn scope_of(&mut self, mut b: u32, name: &str) -> u32 {
        while b != NONE && !self.t.b(b).style().anchoring.anchor_scope.covers(name) {
            self.step();
            b = self.t.b(b).parent;
        }
        b
    }

    /// La regla de nombre que queda tras el `anchor-scope`: un arbol de sombra que se vea.
    fn matches(&self, q: u32, a: u32) -> bool {
        if !self.doc.has_shadow_trees() {
            return true;
        }
        let (x, y) = (self.t.b(q), self.t.b(a));
        let (Some(from), Some(to)) = (x.node, y.node) else { return false };
        let from = name_tree(self.doc, from, x.style().name_scopes.position_anchor);
        tree_sees(self.doc, from, name_tree(self.doc, to, y.style().name_scopes.anchor_name))
    }

    /// El ancla de nombre `name` para la caja `q`: la ultima en el arbol de las que le valen.
    fn target(&mut self, around: &mut Around, q: u32, name: &str) -> Option<u32> {
        let index = self.index();
        let scope = if index.scoped { self.scope_of(q, name) } else { NONE };
        let c = self.candidates(around, &index, name, scope);
        let (order, layer) = (index.order[q as usize], self.layer_of(q));
        // Lo fuera de flujo vale si va antes en el arbol; en la capa superior manda la capa.
        // A una absoluta del bloque contenedor inicial no le vale lo que va fijo al viewport.
        let scrolls = around.cb == NONE && layer == 0 && self.t.b(q).style().layout.position != Position::Fixed;
        let end = if layer == 0 { c.out.partition_point(|e| e.0 < order) } else { c.out.len() };
        let (mut flow, mut out) = (c.flow.len(), end);
        while flow > 0 || out > 0 {
            if !self.step() {
                return None;
            }
            let at = |b: u32| index.order[b as usize];
            let from_flow = flow > 0 && (out == 0 || at(c.flow[flow - 1]) > at(c.out[out - 1].3));
            let (a, ok) = if from_flow {
                flow -= 1;
                (c.flow[flow], true)
            } else {
                out -= 1;
                let (at, x, above, a) = c.out[out];
                let fixed = scrolls && self.t.b(x).style().layout.position == Position::Fixed;
                (a, !fixed && (above < layer || (above == layer && at < order)))
            };
            if ok && a != q && around.rects.contains_key(&a) && self.matches(q, a) {
                return Some(a);
            }
        }
        None
    }

    /// Ordena los fuera de flujo como hay que colocarlos para que sus anclas ya esten: por capa
    /// y en orden de arbol.
    pub(crate) fn sort_oofs(&mut self, oofs: &mut [Oof]) {
        let index = self.index();
        oofs.sort_by_cached_key(|o| (self.layer_of(o.bx), index.order[o.bx as usize]));
    }

    /// El ancla implicita de `q`: el elemento de un pseudoelemento o quien abrio un popover.
    fn implicit(&mut self, around: &mut Around, q: u32) -> Option<u32> {
        let x = self.t.b(q);
        let node = x.node?;
        let node = if x.part == Part::Element { *self.t.implicit.get(&node)? } else { node };
        let a = self.t.box_of(node)?;
        let index = self.index();
        let order = index.order[q as usize];
        let inner = self.reach(a, around.cb)?;
        let ok =
            a != q && around.rects.contains_key(&a) && (!self.t.b(inner).is(OOF) || index.order[inner as usize] < order || self.layer_of(a) < self.layer_of(q));
        ok.then_some(a)
    }

    /// El ancla por defecto de `q`, segun `position-anchor`.
    fn default_anchor(&mut self, around: &mut Around, q: u32, st: &ComputedStyle) -> Option<u32> {
        match &st.anchoring.position_anchor {
            PositionAnchor::Name(n) => self.target(around, q, &n.0),
            PositionAnchor::Auto => self.implicit(around, q),
            // `normal` es `auto` con `position-area` y `none` sin ella.
            PositionAnchor::Normal if st.anchoring.position_area.0.is_some() => self.implicit(around, q),
            PositionAnchor::None | PositionAnchor::Normal => None,
        }
    }

    /// Apunta las anclas que hay en los hijos de `kids` aun sin mirar.
    fn measure(&mut self, around: &mut Around, f: &Frag, kids: &[Link]) {
        let index = self.index();
        if !std::mem::replace(&mut around.lines, true) {
            line_anchors(&mut around.rects, &index, f, 0.0, 0.0);
        }
        let mut stack: Vec<(u32, f32, f32)> = kids[around.seen..].iter().map(|k| (k.frag, k.x, k.y)).collect();
        around.seen = kids.len();
        while let Some((id, x, y)) = stack.pop() {
            let f = self.f.get(id);
            let is = |b: u32| index.anchor.get(b as usize) == Some(&true);
            let inside = |b: u32| index.inside.get(b as usize) == Some(&true);
            if !inside(f.bx) {
                continue;
            }
            if is(f.bx) {
                add_rect(&mut around.rects, f.bx, Rect::new(x, y, f.w, f.h));
            }
            line_anchors(&mut around.rects, &index, f, x, y);
            stack.extend(f.kids.iter().map(|k| (k.frag, x + k.x, y + k.y)));
        }
    }

    /// Coloca una caja fuera de flujo que se ancla: resuelve su estilo contra las anclas y la
    /// coloca con el como cualquier otra.
    pub(crate) fn place_anchored(&mut self, o: &Oof, cb: Rect, reverse: bool, around: &mut Around, f: &Frag, kids: &[Link]) -> Link {
        self.measure(around, f, kids);
        let st = self.t.b(o.bx).style().clone();
        if !st.anchoring.position_try_fallbacks.0.is_empty() {
            return self.place_with_fallbacks(o, &st, cb, reverse, around);
        }
        let plan = self.plan(o.bx, &st, &[], cb, around);
        self.place_plan(o, cb, reverse, plan)
    }

    /// El estilo con el que colocar `q`, con sus anclas resueltas y las vueltas de `tactics`.
    pub(crate) fn plan(&mut self, q: u32, st: &ComputedStyle, tactics: &[TryTactic], cb: Rect, around: &mut Around) -> Plan {
        let default = self.default_anchor(around, q, st);
        let turned = self.t.b(q).is(TURNED);
        let cb_rtl = around.cb != NONE && rtl(self.t.b(around.cb).style());
        let flips = crate::position_try::flips(tactics, turned);
        let flipped;
        let st = if flips.is_empty() {
            st
        } else {
            flipped = crate::position_try::flip_style(st, &flips, cb_rtl, turned);
            &flipped
        };
        // La region de `position-area` es el bloque contenedor tambien para `anchor()`.
        let anchor = default.and_then(|a| around.rects.get(&a).copied());
        let region = anchor.map_or_else(|| Region::all(cb), |a| position_region(st, cb, a, cb_rtl, turned, &flips));
        // Sigue el scroll de su ancla en los ejes en que la mira.
        let mut follows = [false; 2];
        let mut moving = [false; 4];
        // Si mira el ancla por defecto, y si nombra alguna que no esta sin dar alternativa.
        let (mut referenced, mut missing) = (st.anchoring.position_area.0.is_some() || centers(st), false);
        let mut effective = {
            let mut frame = Frame {
                cb: region.area,
                cb_rtl,
                self_rtl: rtl(st),
                turned,
                find: &mut |name| {
                    let a = match name {
                        Some(n) => self.target(around, q, n),
                        None => default,
                    }?;
                    around.rects.get(&a).copied()
                },
            };
            resolve(st, |a, at| {
                let named = a.name.as_ref().map(|n| (frame.find)(Some(&n.0)));
                referenced |= named.is_none();
                missing |= matches!(named, Some(None)) && a.fallback.is_none();
                if matches!(a.kind, AnchorKind::Side(_)) && at < 4 && named.is_none_or(|r| r.is_some() && r == (frame.find)(None)) {
                    follows[usize::from(matches!(at, 0 | 2))] = true;
                    moving[at] = true;
                }
                frame.value(a, at)
            })
        };
        let area = region.area;
        let axes = anchor.map_or_else(Default::default, |a| align_to(&mut effective, &region, cb, a));
        for (m, r) in moving.iter_mut().zip(region.moving) {
            *m |= r;
        }
        // Lo pide si mira el ancla por defecto, hay una señalada y no esta.
        let wanted = match &st.anchoring.position_anchor {
            PositionAnchor::Name(_) | PositionAnchor::Auto => true,
            PositionAnchor::Normal => st.anchoring.position_area.0.is_some(),
            PositionAnchor::None => false,
        };
        let invalid = missing || (wanted && referenced && default.is_none());
        if st.anchoring.position_area.0.is_some() {
            follows = [true; 2];
        }
        for (axis, follows) in axes.iter().zip(&mut follows) {
            *follows |= axis.center.is_some();
        }
        let anchored = Anchored {
            style: Rc::new(effective),
            cb: area,
            anchor: default.unwrap_or(NONE),
            follows: if default.is_some() { follows } else { [false; 2] },
            moving,
            invalid,
            fit: Rect::default(),
            margin_box: Rect::default(),
        };
        Plan { anchored, axes }
    }

    pub(crate) fn place_plan(&mut self, o: &Oof, cb: Rect, reverse: bool, plan: Plan) -> Link {
        let area = plan.anchored.cb;
        self.anchor_axes = plan.axes;
        let mut k = self.place_with(o, area, reverse, plan.anchored);
        self.note_fit(o.bx, &k, area);
        // Quien llama cuenta desde el bloque contenedor, no desde la region.
        (k.x, k.y) = (k.x + area.x - cb.x, k.y + area.y - cb.y);
        k
    }

    /// Apunta el bloque contenedor que dejan los lados de `q` y lo que ocupa con sus margenes,
    /// para saber despues si se sale.
    fn note_fit(&mut self, q: u32, k: &Link, area: Rect) {
        let (w, h) = {
            let f = self.f.get(k.frag);
            (f.w, f.h)
        };
        let Some(a) = self.t.anchored.get_mut(&q) else { return };
        a.fit = inset_box(&a.style, area);
        let s = &a.style.surround;
        let used = |v: &AutoLength, of: f32| v.resolve(of).unwrap_or(0.0);
        let (top, right) = (used(&s.margin_top, area.w), used(&s.margin_right, area.w));
        let (bottom, left) = (used(&s.margin_bottom, area.w), used(&s.margin_left, area.w));
        a.margin_box = Rect::new(area.x + k.x - left, area.y + k.y - top, w + left + right, h + top + bottom);
    }

    /// Coloca `o` con `effective` por estilo de su caja, que despues recupera el suyo.
    fn place_with(&mut self, o: &Oof, cb: Rect, reverse: bool, anchored: Anchored) -> Link {
        let q = o.bx;
        // La medida guardada de la caja vale mientras no cambie lo que da su ancla.
        if self.t.anchored.get(&q).is_none_or(|a| a.style != anchored.style) {
            self.t.bm(q).cache = None;
        }
        let own = self.t.swap_style(q, anchored.style.clone());
        let k = self.place_oof(o, cb, reverse);
        self.t.swap_style(q, own);
        self.t.anchored.insert(q, anchored);
        k
    }
}
