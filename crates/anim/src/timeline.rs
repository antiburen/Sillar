//! Animaciones ligadas a un desplazamiento (`animation-timeline`): su tiempo no sale del reloj
//! sino de una fraccion recorrida que mide quien conoce el diseno y la entrega aqui.

use crate::anim::{Animation, Animations, Clock, Event};
use sillar_css::PseudoElement;
use sillar_css::values::{AnimationTimeline, RangeBound};
use sillar_dom::NodeId;
use sillar_webapi_host::timeline::{CssLink, LinkClock, TimelinePosition, TimelineRef};
use std::time::Instant;

/// Que linea sigue una ligada.
#[derive(Clone, PartialEq, Debug)]
pub enum LinkSource {
    /// La de `animation-timeline`.
    Css(AnimationTimeline),
    /// La que le puso un script.
    Own(TimelineRef),
}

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
    /// "at timeline boundary"). `now` y `range` son lo mismo en fracciones de la linea entera.
    At { at: f32, edge: bool, now: f32, range: (f32, f32) },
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
    pub timeline: &'a LinkSource,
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
    pub(crate) timeline: LinkSource,
    pub(crate) range: Attachment,
    /// Desde donde cuenta: su principio de tramo, o lo que un script haya puesto.
    pub(crate) clock: LinkClock,
    /// Lo que dura el efecto en el tramo, si ya viene en fracciones de el (las de scripts).
    pub(crate) span: Option<f32>,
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
    pub(crate) fn new(timeline: LinkSource, range: Attachment, old: Option<Box<Link>>) -> Option<Box<Link>> {
        match old {
            _ if timeline == LinkSource::Css(AnimationTimeline::Auto) => None,
            Some(old) if old.timeline == timeline && old.range == range => Some(old),
            old => Some(Box::new(Link {
                timeline,
                range,
                clock: LinkClock::Auto,
                span: None,
                ranges: None,
                state: TimelineState::Inactive,
                shared_out: false,
                hidden: false,
                phase: old.map_or(Phase::Idle, |o| o.phase),
                active_time: 0.0,
            })),
        }
    }

    /// Cuanto lleva de su tramo, a `rate`: 0 en su principio y 1 en su final.
    pub(crate) fn progress(&self, rate: f32) -> Option<f32> {
        let TimelineState::At { at, now, range: (from, to), .. } = self.state else { return None };
        if self.hidden {
            return None;
        }
        let length = to - from;
        let of = |t: f32| match length > 1e-9 {
            true => (t / length).clamp(-1e12, 1e12),
            false if t > 0.0 => 2.0,
            false => -1.0,
        };
        Some(match self.clock {
            // Desde el principio del tramo; hacia atras, desde su final.
            LinkClock::Auto if rate < 0.0 => (at - 1.0) * rate,
            LinkClock::Auto => at * rate,
            LinkClock::Start(start) => of((now - start) * rate),
            LinkClock::Hold(held) => of(held),
        })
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
            Some(l) => {
                let whole = l.span.unwrap_or_else(|| self.whole());
                // Antes de su tramo esta antes de empezar aunque no dure nada.
                l.progress(self.clock.rate).map_or(0.0, |p| if p < 0.0 && whole <= 0.0 { -1.0 } else { p * whole })
            }
        }
    }

    /// Esta en el final de su tramo y en un tope del desplazamiento, que aun es parte de la fase
    /// activa. Con vueltas sin fin no hay fase activa: duran cero (scroll-animations-1 4.1).
    pub(crate) fn at_timeline_end(&self) -> bool {
        let at_end = |l: &Link| match (l.state, l.progress(self.clock.rate)) {
            (TimelineState::At { edge, .. }, Some(p)) => (edge && (p - 1.0).abs() < 1e-5) || (l.span.unwrap_or_else(|| self.whole()) <= 0.0 && p >= 0.0),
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
            events.push(Event { node, pseudo, kind, name: self.name.clone(), elapsed, id: self.handle.id, late: 0.0, generation: 0 });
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
    if let Some(p) = old.progress(clock.rate) {
        let paused = clock.paused.is_some();
        *clock = Clock { start: now, offset: p * whole, rate: clock.rate, paused: paused.then_some(now) };
    }
}

impl Animations {
    /// Alguna animacion sigue una linea de desplazamiento: sin ninguna no hay nada que medir.
    pub fn has_timelines(&self) -> bool {
        !self.linked.is_empty() || self.scripted_linked > 0
    }

    /// Alguna ligada sigue una linea por su nombre.
    pub fn names_timelines(&self) -> bool {
        let named = |a: &Animation| a.link.as_ref().is_some_and(|l| matches!(l.timeline, LinkSource::Css(AnimationTimeline::Name(_))));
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
    pub fn hide_timelines(&mut self, which: &mut dyn FnMut(NodeId, Option<PseudoElement>, &LinkSource) -> bool) -> bool {
        let mut any = false;
        let mut hide = |node, pseudo, a: &mut Animation| {
            if let Some(link) = &mut a.link {
                link.hidden = which(node, pseudo, &link.timeline);
                any |= link.hidden;
            }
        };
        for &(node, pseudo) in &self.linked {
            for a in self.targets.get_mut(&(node, pseudo)).into_iter().flat_map(|t| &mut t.animations) {
                hide(node, pseudo, a);
            }
        }
        for s in &mut self.scripted {
            hide(s.node, s.pseudo, &mut s.anim);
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
        let mut measure = |node, pseudo, a: &mut Animation| {
            let paused = a.clock.paused.is_some();
            let named = a.has_ranged_frames();
            let rate = a.clock.rate;
            let Some(link) = &mut a.link else { return false };
            // Una detenida ya medida conserva lo suyo, salvo que le falten sus tramos con nombre.
            let measured = link.progress(rate).is_some() && (!named || link.ranges.is_some());
            if a.cancelled || (paused && link.clock == LinkClock::Auto && measured) {
                return true;
            }
            let found = resolve(&Query { node, pseudo, timeline: &link.timeline, range: &link.range, named });
            if found.state != link.state {
                // El final de su recorrido; hacia atras, su principio.
                let ended = |l: &Link| l.progress(rate).is_some_and(|p| if rate < 0.0 { p <= 0.0 } else { p >= 1.0 });
                // Tambien cuando pasa a estar activa o deja de estarlo: lo que un script espera
                // de ella puede cumplirse entonces.
                let seen = |l: &Link| (ended(l), matches!(l.state, TimelineState::At { .. }));
                let before = seen(link);
                link.state = found.state;
                *crossed |= seen(link) != before;
                moved = true;
            }
            if found.ranges != link.ranges {
                link.ranges = found.ranges;
                a.place_frames();
                moved = true;
            }
            true
        };
        self.linked.retain(|&(node, pseudo)| {
            let Some(target) = targets.get_mut(&(node, pseudo)) else { return false };
            let mut any = false;
            for a in &mut target.animations {
                any |= measure(node, pseudo, a);
            }
            any
        });
        for s in &mut self.scripted {
            measure(s.node, s.pseudo, &mut s.anim);
        }
        moved
    }

    /// La linea que sigue la animacion de CSS `id`, y de quien es.
    pub fn css_link(&self, id: u64) -> Option<(NodeId, Option<PseudoElement>, &LinkSource)> {
        self.targets.iter().find_map(|(&(node, pseudo), t)| {
            let link = t.animations.iter().find(|a| a.id() == id)?.link.as_ref()?;
            Some((node, pseudo, &link.timeline))
        })
    }
}

impl Link {
    /// Lo que se cuenta de ella a los scripts.
    pub(crate) fn told(&self) -> CssLink {
        let position = match self.state {
            TimelineState::At { now, range, .. } if !self.hidden => Some(TimelinePosition { now, range, cover: None }),
            _ => None,
        };
        CssLink { position, clock: self.clock, range: [self.range.start.clone(), self.range.end.clone()], shared_out: self.shared_out }
    }
}
