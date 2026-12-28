//! `position-try-fallbacks` (css-anchor-position-1): cual de las alternativas se usa, y las
//! vueltas (`flip-block`, `flip-start`...) que se dan a un estilo.
//!
//! La alternativa elegida se conserva mientras la caja quepa con ella. Si no cabe se prueban las
//! demas, cada una con una colocacion; si no cabe ninguna, se queda la que habia. El trabajo de
//! las pruebas tiene tope por pasada, y dentro de una prueba las cajas de dentro no prueban.

use crate::anchor::{Around, inset_box};
use crate::engine::Engine;
use crate::fragment::{Link, Oof};
use crate::geom::Rect;
use crate::limits::{MAX_TRY_WORK, TRY_WORK_PER_BOX};
use crate::tree::flag::TURNED;
use sillar_css::anchor::{AnchorDim, AnchorFn, AnchorKind, AnchorSide, AreaSpan};
use sillar_css::position_try::{MAX_POSITION_TRIES, PositionTryFallbacks, PositionTryOrder, PositionTryStyle, TryTactic};
use sillar_css::values::*;
use sillar_css::{ComputedStyle, DeclarationBlock, LengthPercentage};
use sillar_dom::NodeId;
use std::rc::Rc;

/// La alternativa que se uso la ultima vez en una caja.
pub(crate) struct Choice {
    fallbacks: PositionTryFallbacks,
    order: PositionTryOrder,
    rules: Vec<Option<Rc<DeclarationBlock>>>,
    /// 0, el estilo propio; `n`, la alternativa `n - 1`.
    option: usize,
    /// Cuanto se habia movido el ancla al elegirla.
    pub shift: (f32, f32),
}

/// Una vuelta en los ejes de la maqueta.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flip {
    X,
    Y,
    /// Intercambia los ejes.
    Start,
}

pub(crate) fn flips(tactics: &[TryTactic], turned: bool) -> Vec<Flip> {
    let physical = |x: bool| if x != turned { Flip::X } else { Flip::Y };
    tactics
        .iter()
        .map(|t| match t {
            TryTactic::FlipBlock => Flip::Y,
            TryTactic::FlipInline => Flip::X,
            TryTactic::FlipX => physical(true),
            TryTactic::FlipY => physical(false),
            TryTactic::FlipStart => Flip::Start,
        })
        .collect()
}

/// Las pistas de `position-area` (horizontal, vertical) con las vueltas dadas.
pub(crate) fn flip_spans(spans: &mut [Option<AreaSpan>; 2], flips: &[Flip], cb_rtl: bool) {
    use AreaSpan as S;
    let mirrored = |s: Option<AreaSpan>| {
        s.map(|s| match s {
            S::Start => S::End,
            S::End => S::Start,
            S::SpanStart => S::SpanEnd,
            S::SpanEnd => S::SpanStart,
            s => s,
        })
    };
    for f in flips {
        match f {
            Flip::X => spans[0] = mirrored(spans[0]),
            Flip::Y => spans[1] = mirrored(spans[1]),
            // De derecha a izquierda, el principio de la linea esta al otro lado.
            Flip::Start if cb_rtl => *spans = [mirrored(spans[1]), mirrored(spans[0])],
            Flip::Start => spans.swap(0, 1),
        }
    }
}

/// El lado de `anchor()` tras la vuelta.
fn flip_side(side: AnchorSide, f: Flip, turned: bool, cb_rtl: bool) -> AnchorSide {
    use AnchorSide as S;
    // Los nombres fisicos, en los ejes de la pagina.
    let x = (f == Flip::X) != turned;
    match (f, side) {
        (Flip::Start, S::Top) => {
            if cb_rtl {
                S::Right
            } else {
                S::Left
            }
        }
        (Flip::Start, S::Left) => {
            if cb_rtl {
                S::Bottom
            } else {
                S::Top
            }
        }
        (Flip::Start, S::Bottom) => {
            if cb_rtl {
                S::Left
            } else {
                S::Right
            }
        }
        (Flip::Start, S::Right) => {
            if cb_rtl {
                S::Top
            } else {
                S::Bottom
            }
        }
        (Flip::Start, s) => s,
        (_, S::Left) if x => S::Right,
        (_, S::Right) if x => S::Left,
        (_, S::Top) if !x => S::Bottom,
        (_, S::Bottom) if !x => S::Top,
        (_, S::Start) => S::End,
        (_, S::End) => S::Start,
        (_, S::SelfStart) => S::SelfEnd,
        (_, S::SelfEnd) => S::SelfStart,
        (_, S::Percent { value, math }) => S::Percent { value: 100.0 - value, math },
        (_, s) => s,
    }
}

/// Una funcion de ancla en una propiedad del eje `across` (el horizontal) tras la vuelta.
fn flip_function(a: &mut AnchorFn, f: Flip, across: bool, turned: bool, cb_rtl: bool) {
    use AnchorDim as D;
    match &mut a.kind {
        // Solo cambia lo que se mira en el eje que se da la vuelta.
        AnchorKind::Side(side) if f == Flip::Start || (f == Flip::X) == across => *side = flip_side(*side, f, turned, cb_rtl),
        AnchorKind::Size(Some(dim)) if f == Flip::Start => {
            *dim = match dim {
                D::Width => D::Height,
                D::Height => D::Width,
                D::Block => D::Inline,
                D::Inline => D::Block,
                D::SelfBlock => D::SelfInline,
                D::SelfInline => D::SelfBlock,
            }
        }
        _ => {}
    }
}

fn mirrored_align(a: Align) -> Align {
    use AlignKind as K;
    let kind = match a.kind {
        K::Start => K::End,
        K::End => K::Start,
        K::SelfStart => K::SelfEnd,
        K::SelfEnd => K::SelfStart,
        K::FlexStart => K::FlexEnd,
        K::FlexEnd => K::FlexStart,
        K::Left => K::Right,
        K::Right => K::Left,
        k => k,
    };
    Align { kind, ..a }
}

/// `left` y `right` de `align-self`, que solo valen en `justify-self`, al cambiar de eje.
fn along(a: Align) -> Align {
    let kind = match a.kind {
        AlignKind::Left => AlignKind::Start,
        AlignKind::Right => AlignKind::End,
        k => k,
    };
    Align { kind, ..a }
}

/// `st` con sus lados, margenes, medidas y alineacion propia vueltos.
pub(crate) fn flip_style(st: &ComputedStyle, flips: &[Flip], cb_rtl: bool, turned: bool) -> ComputedStyle {
    use std::mem::swap;
    let mut t = st.clone();
    for &f in flips {
        let l = Rc::make_mut(&mut t.layout);
        let s = Rc::make_mut(&mut t.surround);
        // Las funciones de ancla se cambian antes de moverlas, sabiendo en que eje estan.
        let turn = |v: &LengthPercentage, across: bool| v.rewrite_anchors(&|a| flip_function(a, f, across, turned, cb_rtl));
        let auto = |v: &mut AutoLength, across: bool| {
            if let AutoLength::Length(x) = v
                && x.has_anchor()
            {
                *x = turn(x, across);
            }
        };
        for (v, across) in [(&mut l.top, false), (&mut l.right, true), (&mut l.bottom, false), (&mut l.left, true)] {
            auto(v, across);
        }
        for (v, across) in [(&mut s.margin_top, false), (&mut s.margin_right, true), (&mut s.margin_bottom, false), (&mut s.margin_left, true)] {
            auto(v, across);
        }
        let sizes = [(&mut l.width, true), (&mut l.min_width, true), (&mut l.max_width, true)];
        for (v, across) in sizes.into_iter().chain([(&mut l.height, false), (&mut l.min_height, false), (&mut l.max_height, false)]) {
            if let Size::Length(x) = v
                && x.has_anchor()
            {
                *x = turn(x, across);
            }
        }
        match f {
            Flip::X => {
                swap(&mut l.left, &mut l.right);
                swap(&mut s.margin_left, &mut s.margin_right);
                let flex = Rc::make_mut(&mut t.flex);
                flex.justify_self = mirrored_align(flex.justify_self);
            }
            Flip::Y => {
                swap(&mut l.top, &mut l.bottom);
                swap(&mut s.margin_top, &mut s.margin_bottom);
                let flex = Rc::make_mut(&mut t.flex);
                flex.align_self = mirrored_align(flex.align_self);
            }
            Flip::Start => {
                if cb_rtl {
                    swap(&mut l.top, &mut l.right);
                    swap(&mut l.bottom, &mut l.left);
                    swap(&mut s.margin_top, &mut s.margin_right);
                    swap(&mut s.margin_bottom, &mut s.margin_left);
                } else {
                    swap(&mut l.top, &mut l.left);
                    swap(&mut l.bottom, &mut l.right);
                    swap(&mut s.margin_top, &mut s.margin_left);
                    swap(&mut s.margin_bottom, &mut s.margin_right);
                }
                swap(&mut l.width, &mut l.height);
                swap(&mut l.min_width, &mut l.min_height);
                swap(&mut l.max_width, &mut l.max_height);
                let flex = Rc::make_mut(&mut t.flex);
                swap(&mut flex.align_self, &mut flex.justify_self);
                flex.align_self = along(flex.align_self);
            }
        }
    }
    t
}

impl Engine<'_> {
    /// El estilo y las vueltas de la opcion `k`; `None` si nombra una regla que no hay.
    fn option(&self, q: u32, st: &Rc<ComputedStyle>, k: usize) -> Option<(Rc<ComputedStyle>, Box<[TryTactic]>)> {
        if k == 0 {
            return Some((st.clone(), Box::default()));
        }
        let o = &st.anchoring.position_try_fallbacks.0[k - 1];
        let mut style = st.clone();
        if o.name.is_some() {
            let rule: &PositionTryStyle = st.position_tries.as_ref()?.get(k - 1)?.as_ref()?;
            style = if self.t.b(q).is(TURNED) { crate::vertical::turned(&rule.style) } else { rule.style.clone() };
        }
        if let Some(area) = o.area {
            Rc::make_mut(&mut Rc::make_mut(&mut style).anchoring).position_area = area;
        }
        Some((style, o.tactics.clone()))
    }

    /// Las pruebas que caben aun en esta pasada.
    fn may_try(&self) -> bool {
        self.try_work < MAX_TRY_WORK + TRY_WORK_PER_BOX * self.t.boxes.len()
    }

    pub(crate) fn place_with_fallbacks(&mut self, o: &Oof, st: &Rc<ComputedStyle>, cb: Rect, reverse: bool, around: &mut Around) -> Link {
        let q = o.bx;
        let key: Option<(NodeId, crate::tree::Part)> = self.t.b(q).node.map(|n| (n, self.t.b(q).part));
        let fallbacks = st.anchoring.position_try_fallbacks.clone();
        let count = fallbacks.0.len().min(MAX_POSITION_TRIES);
        let rules: Vec<_> = st.position_tries.iter().flat_map(|t| t.iter()).map(|t| t.as_ref().map(|t| t.rule.clone())).collect();
        let order = st.anchoring.position_try_order;
        let prior = key.and_then(|k| self.t.chosen.get(&k)).filter(|c| c.fallbacks == fallbacks && c.order == order && c.rules == rules);
        let (mut chosen, shift, fresh) = prior.map_or((0, (0.0, 0.0), true), |c| (c.option, c.shift, false));
        if self.option(q, st, chosen).is_none() {
            chosen = 0;
        }
        let place = |e: &mut Self, k: usize, around: &mut Around| {
            let (style, tactics) = e.option(q, st, k)?;
            let plan = e.plan(q, &style, &tactics, cb, around);
            let link = e.place_plan(o, cb, reverse, plan);
            let fits = e.t.anchored.get(&q).is_none_or(|a| {
                let by = |i: usize, d: f32| if a.follows[i] { d } else { 0.0 };
                !a.overflows((by(0, shift.0), by(1, shift.1)))
            });
            Some((link, fits))
        };
        let Some((mut link, fits)) = place(self, chosen, around) else {
            let plan = self.plan(q, st, &[], cb, around);
            return self.place_plan(o, cb, reverse, plan);
        };
        if !fits && self.trying == 0 && self.may_try() {
            let mut others: Vec<(usize, f32)> = Vec::new();
            for k in (0..=count).filter(|&k| k != chosen) {
                let Some((style, tactics)) = self.option(q, st, k) else { continue };
                // Con `most-*`, por lo que deja cada una a la caja.
                let room = match order {
                    PositionTryOrder::Normal => 0.0,
                    _ if k == 0 => f32::INFINITY,
                    order => {
                        let plan = self.plan(q, &style, &tactics, cb, around);
                        let r = inset_box(&plan.anchored.style, plan.anchored.cb);
                        let turned = self.t.b(q).is(TURNED);
                        match order {
                            PositionTryOrder::MostWidth => {
                                if turned {
                                    r.h
                                } else {
                                    r.w
                                }
                            }
                            PositionTryOrder::MostHeight => {
                                if turned {
                                    r.w
                                } else {
                                    r.h
                                }
                            }
                            PositionTryOrder::MostInlineSize => r.w,
                            _ => r.h,
                        }
                    }
                };
                others.push((k, room));
            }
            others.sort_by(|a, b| b.1.total_cmp(&a.1));
            for (k, _) in others {
                if !self.may_try() {
                    break;
                }
                let before = self.stats.laid_out;
                self.trying += 1;
                let tried = place(self, k, around);
                self.trying -= 1;
                self.try_work += self.stats.laid_out - before + 1;
                if tried.is_some_and(|t| t.1) {
                    chosen = k;
                    break;
                }
            }
            // La definitiva se coloca otra vez, ya con las pruebas de dentro.
            self.t.bm(q).cache = None;
            if let Some((l, _)) = place(self, chosen, around) {
                link = l;
            }
        }
        if let Some(key) = key.filter(|_| self.trying == 0) {
            self.fresh_choice |= fresh;
            self.t.chosen.insert(key, Choice { fallbacks, order, rules, option: chosen, shift });
        }
        link
    }
}
