//! Animaciones ligadas a un desplazamiento (`animation-timeline`): su tiempo no sale del reloj
//! sino de una fraccion recorrida que mide quien conoce el diseno y la entrega aqui.

use crate::anim::{Animation, Animations, Clock, Event};
use rsm_css::PseudoElement;
use rsm_css::values::{AnimationTimeline, RangeBound};
use rsm_dom::NodeId;
use std::time::Instant;

/// Donde esta la linea de tiempo de una animacion.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TimelineState {
    /// No hay linea: `none` o un nombre que nadie declara.
    Missing,
    /// La hay, pero no tiene recorrido (o aun no se ha medido).
    Inactive,
    /// Donde esta dentro del tramo que la animacion ocupa (`animation-range`): 0 en su principio
    /// y 1 en su final, y fuera de ellos antes o despues. `edge` dice que el desplazamiento esta
    /// en un tope, donde el final del tramo aun es parte de la fase activa (web-animations-2,
    /// "at timeline boundary").
    At { at: f32, edge: bool },
}

/// `animation-range-start` y `animation-range-end` de una ligada.
#[derive(Clone, PartialEq, Debug)]
pub struct Attachment {
    pub start: RangeBound,
    pub end: RangeBound,
}

impl Default for Attachment {
    fn default() -> Self {
        Self { start: RangeBound::NORMAL, end: RangeBound::NORMAL }
    }
}

/// Principio y final de cada tramo con nombre, en las medidas de [`TimelineState::At`] y en el
/// orden de `TimelineRangeName`.
pub type NamedRanges = [(f32, f32); 7];

/// Lo que se pregunta de una ligada.
pub struct Query<'a> {
    pub node: NodeId,
    pub pseudo: Option<PseudoElement>,
    pub timeline: &'a AnimationTimeline,
    pub range: &'a Attachment,
    /// Tiene fotogramas clave en tramos con nombre: hacen falta las medidas de estos.
    pub named: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Measured {
    pub state: TimelineState,
    /// `None` si la linea no tiene tramos con nombre o nadie los pidio.
    pub ranges: Option<NamedRanges>,
}

impl From<TimelineState> for Measured {
    fn from(state: TimelineState) -> Self {
        Self { state, ranges: None }
    }
}

/// Fase de una animacion ligada, para sus sucesos (css-animations-2, "event dispatch").
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Idle,
    Before,
    Active,
    After,
}

pub(crate) struct Link {
    pub(crate) timeline: AnimationTimeline,
    pub(crate) range: Attachment,
    pub(crate) ranges: Option<NamedRanges>,
    pub(crate) state: TimelineState,
    /// La duracion es la que sale de repartir la linea: a los scripts aun no se les da.
    pub(crate) shared_out: bool,
    /// Al imprimir, la del documento no esta activa (scroll-animations-1 2.1).
    hidden: bool,
    phase: Phase,
    /// Tiempo de la fase activa en la ultima pasada: el `elapsedTime` de `animationcancel`.
    active_time: f32,
}

impl Link {
    /// El enlace que pide `timeline`, conservando de `old` lo medido si es la misma linea y el
    /// mismo tramo; `None` con el reloj.
    pub(crate) fn new(timeline: AnimationTimeline, range: Attachment, old: Option<Box<Link>>) -> Option<Box<Link>> {
        match old {
            _ if timeline == AnimationTimeline::Auto => None,
            Some(old) if old.timeline == timeline && old.range == range => Some(old),
            old => Some(Box::new(Link {
                timeline,
                range,
                ranges: None,
                state: TimelineState::Inactive,
                shared_out: false,
                hidden: false,
                phase: old.map_or(Phase::Idle, |o| o.phase),
                active_time: 0.0,
            })),
        }
    }

    pub(crate) fn progress(&self) -> Option<f32> {
        match self.state {
            TimelineState::At { at, .. } if !self.hidden => Some(at),
            _ => None,
        }
    }
}

/// Retraso mas fase activa: lo que la linea entera representa.
pub(crate) fn whole(delay: f32, duration: f32, count: f32) -> f32 {
    let total = delay + duration * count;
    if total.is_finite() { total.max(0.0) } else { 0.0 }
}

impl Animation {
    pub(crate) fn whole(&self) -> f32 {
        whole(self.delay, self.duration, self.count)
    }

    /// Tiempo actual: el del reloj, o la parte recorrida de la linea.
    pub(crate) fn time(&self, now: Instant) -> f32 {
        match &self.link {
            None => self.clock.time(now),
            // Antes de su tramo esta antes de empezar aunque no dure nada.
            Some(l) => l.progress().map_or(0.0, |p| if p < 0.0 && self.whole() <= 0.0 { -1.0 } else { p * self.whole() }),
        }
    }

    /// Esta en el final de su tramo y en un tope del desplazamiento, que aun es parte de la fase
    /// activa. Con vueltas sin fin no hay fase activa: duran cero (scroll-animations-1 4.1).
    pub(crate) fn at_timeline_end(&self) -> bool {
        let at_end = |l: &Link| match l.state {
            TimelineState::At { at, edge } => !l.hidden && ((edge && (at - 1.0).abs() < 1e-5) || (self.whole() <= 0.0 && at >= 0.0)),
            _ => false,
        };
        self.count.is_finite() && self.link.as_deref().is_some_and(at_end)
    }

    /// Los sucesos de una ligada: segun la fase de antes y la de ahora, en los dos sentidos.
    pub(crate) fn link_events(&mut self, node: NodeId, pseudo: Option<PseudoElement>, now: Instant, events: &mut Vec<Event>) {
        let local = self.local(now);
        let active = if self.duration > 0.0 { self.duration * self.count } else { 0.0 };
        let at_end = self.at_timeline_end();
        let Some(link) = &mut self.link else { return };
        let phase = match link.state {
            TimelineState::At { .. } if local < 0.0 => Phase::Before,
            TimelineState::At { .. } if local < active || at_end => Phase::Active,
            TimelineState::At { .. } => Phase::After,
            TimelineState::Missing | TimelineState::Inactive => Phase::Idle,
        };
        let was = std::mem::replace(&mut link.phase, phase);
        let cancelled_at = std::mem::replace(&mut link.active_time, local.clamp(0.0, active.max(0.0)));
        let previous = self.turn;
        let turn = match phase {
            Phase::Active if self.duration > 0.0 => (local / self.duration).floor().min((self.count.ceil() - 1.0).max(0.0)),
            _ => self.turn,
        };
        let turned = was == Phase::Active && phase == Phase::Active && turn != previous;
        self.turn = turn;
        // El borde de vuelta que se cruza: hacia atras, el de despues (css-animations-2 5.1).
        let boundary = if previous > turn { turn + 1.0 } else { turn };
        let start = (-self.delay).clamp(0.0, active.max(0.0));
        let kinds: &[(&str, f32)] = match (was, phase) {
            (Phase::Idle | Phase::Before, Phase::Active) => &[("animationstart", start)],
            (Phase::Idle | Phase::Before, Phase::After) => &[("animationstart", start), ("animationend", active)],
            (Phase::Active, Phase::Before) => &[("animationend", start)],
            (Phase::Active, Phase::After) => &[("animationend", active)],
            (Phase::After, Phase::Active) => &[("animationstart", active)],
            (Phase::After, Phase::Before) => &[("animationstart", active), ("animationend", start)],
            (Phase::Before | Phase::Active, Phase::Idle) => &[("animationcancel", cancelled_at)],
            _ if turned => &[("animationiteration", boundary * self.duration)],
            _ => &[],
        };
        for &(kind, elapsed) in kinds {
            events.push(Event { node, pseudo, kind, name: self.name.clone(), elapsed, id: self.handle.id });
        }
    }

    /// Al retirarla habia algo que cancelar.
    pub(crate) fn cancels(&self) -> bool {
        match &self.link {
            None => !self.over && !self.cancelled,
            Some(l) => !self.cancelled && matches!(l.phase, Phase::Before | Phase::Active),
        }
    }
}

/// Deja de seguir la linea y sigue con el reloj desde la misma fraccion.
pub(crate) fn unlink(clock: &mut Clock, old: &Link, whole: f32, now: Instant) {
    if let Some(p) = old.progress() {
        let paused = clock.paused.is_some();
        *clock = Clock { start: now, offset: p * whole, rate: clock.rate, paused: paused.then_some(now) };
    }
}

impl Animations {
    /// Alguna animacion sigue una linea de desplazamiento: sin ninguna no hay nada que medir.
    pub fn has_timelines(&self) -> bool {
        !self.linked.is_empty()
    }

    /// Alguna ligada sigue una linea por su nombre.
    pub fn names_timelines(&self) -> bool {
        let named = |a: &Animation| a.link.as_ref().is_some_and(|l| matches!(l.timeline, AnimationTimeline::Name(_)));
        self.linked.iter().any(|k| self.targets.get(k).is_some_and(|t| t.animations.iter().any(named)))
    }

    /// Hay algo que medir aunque no se haya desplazado nada; lo olvida.
    pub fn take_unmeasured(&mut self) -> bool {
        std::mem::take(&mut self.unmeasured)
    }

    /// Alguna ligada llego al final de su linea o salio de el: su `playState` y su `finished`
    /// cambian aunque no haya sucesos.
    pub fn crossed_end(&self) -> bool {
        self.crossed
    }

    /// Lo mismo, y lo olvida.
    pub fn take_crossed_end(&mut self) -> bool {
        std::mem::take(&mut self.crossed)
    }

    /// Deja sin efecto, hasta [`Self::show_timelines`], las que `which` diga. Devuelve si alguna.
    pub fn hide_timelines(&mut self, which: &mut dyn FnMut(NodeId, Option<PseudoElement>, &AnimationTimeline) -> bool) -> bool {
        let mut any = false;
        for &(node, pseudo) in &self.linked {
            for link in self.targets.get_mut(&(node, pseudo)).into_iter().flat_map(|t| &mut t.animations).filter_map(|a| a.link.as_mut()) {
                link.hidden = which(node, pseudo, &link.timeline);
                any |= link.hidden;
            }
        }
        any
    }

    pub fn show_timelines(&mut self) {
        self.hide_timelines(&mut |_, _, _| false);
    }

    /// Pregunta a `resolve` donde esta la linea de cada animacion ligada. Devuelve `true` si
    /// alguna se ha movido: entonces toca [`Self::apply`]. Las detenidas conservan lo suyo.
    pub fn update_timelines(&mut self, resolve: &mut dyn FnMut(&Query) -> Measured) -> bool {
        let mut moved = false;
        let targets = &mut self.targets;
        let crossed = &mut self.crossed;
        self.linked.retain(|&(node, pseudo)| {
            let Some(target) = targets.get_mut(&(node, pseudo)) else { return false };
            let mut any = false;
            for a in &mut target.animations {
                let paused = a.clock.paused.is_some();
                let named = a.has_ranged_frames();
                let Some(link) = &mut a.link else { continue };
                any = true;
                if a.cancelled || (paused && link.progress().is_some()) {
                    continue;
                }
                let found = resolve(&Query { node, pseudo, timeline: &link.timeline, range: &link.range, named });
                if found.state != link.state {
                    let ended = |s| matches!(s, TimelineState::At { at, .. } if at >= 1.0);
                    *crossed |= ended(found.state) != ended(link.state);
                    link.state = found.state;
                    moved = true;
                }
                if found.ranges != link.ranges {
                    link.ranges = found.ranges;
                    a.place_frames();
                    moved = true;
                }
            }
            any
        });
        moved
    }
}
