//! Cuando esta activa cada animacion. Los intervalos se deciden por orden de tiempo, con una cola
//! de sucesos: un principio o un final puede pedir otros en las animaciones que dependen de el.
//!
//! Cada animacion solo empieza en instantes cada vez mayores, asi que un ciclo de sincronia sin
//! desplazamiento se corta solo; uno que avanza muy despacio, o que pide demasiado, lo corta el
//! presupuesto de [`MAX_STEPS`] y [`MAX_QUEUE`].

use crate::Restart;
use crate::limits::{MAX_INSTANCES, MAX_JUMP, MAX_QUEUE, MAX_SECONDS, MAX_STEPS, STEPS_PER_SECOND};
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

/// Lo que una animacion declara sobre su tiempo.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Timing {
    /// Principios escritos como desplazamiento.
    pub begin: Vec<f64>,
    /// Finales escritos como desplazamiento, ordenados.
    pub end: Vec<f64>,
    /// `end` tiene algo que no es un desplazamiento: sin un final conocido, el intervalo se abre.
    pub end_open: bool,
    pub dur: Option<f64>,
    pub repeat_count: Option<f64>,
    pub repeat_dur: Option<f64>,
    pub restart: Restart,
}

impl Timing {
    /// Cuanto dura activa si nada la corta.
    fn active(&self) -> f64 {
        let limit = self.repeat_dur.unwrap_or(f64::INFINITY);
        match self.dur {
            None => limit,
            Some(d) if self.repeat_count.is_none() && self.repeat_dur.is_none() => d,
            Some(d) => self.repeat_count.map_or(f64::INFINITY, |n| n * d).min(limit),
        }
    }
}

/// `from` pide un instante en `to` al empezar, o al acabar con `on_end`, para su lista `end` con
/// `into_end` y para la `begin` sin el.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Link {
    pub from: usize,
    pub on_end: bool,
    pub to: usize,
    pub into_end: bool,
    pub offset: f64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Interval {
    pub begin: f64,
    pub end: f64,
    generation: u32,
    ended: bool,
}

#[derive(Debug, Default)]
struct State {
    current: Option<Interval>,
    /// Finales pedidos por sincronia.
    ends: Vec<f64>,
    generation: u32,
}

#[derive(Debug, Clone, Copy)]
enum Event {
    Begin(usize),
    End(usize),
    Finish(usize, u32),
}

/// Un suceso en la cola: por tiempo y, a igualdad, en el orden en que se pidio.
#[derive(Debug)]
struct Queued(f64, u64, Event);

impl PartialEq for Queued {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Queued {}
impl PartialOrd for Queued {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Queued {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0).then(self.1.cmp(&other.1))
    }
}

/// Los intervalos de todas las animaciones hasta `now`.
#[derive(Debug, Default)]
pub(crate) struct Schedule {
    timings: Vec<Timing>,
    /// Los enlaces de cada origen.
    links: Vec<Vec<Link>>,
    states: Vec<State>,
    queue: BinaryHeap<Reverse<Queued>>,
    pushed: u64,
    pub now: f64,
    /// Sucesos atendidos en total (para medir el trabajo en las pruebas).
    pub steps: u64,
    /// Demasiados sucesos de una vez: la sincronia se paro.
    pub halted: bool,
    /// Lo que queda por gastar en este avance.
    left: usize,
}

impl Schedule {
    /// Todo desde el principio del documento, sin nada atendido todavia.
    pub fn new(timings: Vec<Timing>, links: &[Link]) -> Self {
        let mut by_source: Vec<Vec<Link>> = vec![Vec::new(); timings.len()];
        for &l in links {
            by_source[l.from].push(l);
        }
        let states = timings.iter().map(|_| State::default()).collect();
        let mut s = Self { timings, links: by_source, states, ..Self::default() };
        s.restart();
        s
    }

    fn restart(&mut self) {
        self.states.iter_mut().for_each(|s| *s = State::default());
        self.queue.clear();
        (self.pushed, self.now, self.halted) = (0, f64::NEG_INFINITY, false);
        for i in 0..self.timings.len() {
            for k in 0..self.timings[i].begin.len() {
                let at = self.timings[i].begin[k];
                self.push(at, Event::Begin(i));
            }
        }
    }

    fn halt(&mut self) {
        self.halted = true;
        self.queue.clear();
    }

    /// Gasta una unidad del presupuesto del avance.
    fn spend(&mut self) -> bool {
        if self.left == 0 {
            self.halt();
        }
        self.left = self.left.saturating_sub(1);
        !self.halted
    }

    fn push(&mut self, at: f64, event: Event) {
        if self.queue.len() >= MAX_QUEUE {
            self.halt();
        }
        if !self.halted && at.is_finite() && at.abs() <= MAX_SECONDS {
            self.pushed += 1;
            self.queue.push(Reverse(Queued(at, self.pushed, event)));
        }
    }

    /// Lleva el reloj a `t`; hacia atras se vuelve a empezar.
    pub fn advance(&mut self, t: f64) {
        let t = if t.is_finite() { t.clamp(0.0, MAX_SECONDS) } else { 0.0 };
        if t < self.now {
            self.restart();
        }
        let jumped = (t - self.now.max(0.0)).max(0.0) as usize;
        self.left = MAX_STEPS.saturating_add(jumped.saturating_mul(STEPS_PER_SECOND)).min(MAX_JUMP);
        self.now = t;
        while self.queue.peek().is_some_and(|q| q.0.0 <= t) && self.spend() {
            self.steps += 1;
            if let Some(Reverse(Queued(at, _, event))) = self.queue.pop() {
                self.handle(at, event);
            }
        }
    }

    fn handle(&mut self, at: f64, event: Event) {
        match event {
            Event::Begin(i) => self.begin(i, at),
            Event::End(i) => {
                let s = &mut self.states[i];
                if s.ends.len() >= MAX_INSTANCES {
                    s.ends.remove(0);
                }
                s.ends.push(at);
                if let Some(c) = &mut s.current
                    && !c.ended
                    && at >= c.begin
                    && at < c.end
                {
                    c.end = at;
                    let generation = c.generation;
                    self.push(at, Event::Finish(i, generation));
                }
            }
            Event::Finish(i, generation) => {
                if let Some(c) = &mut self.states[i].current
                    && c.generation == generation
                    && !c.ended
                    && c.end == at
                {
                    c.ended = true;
                    self.notify(i, true, at);
                }
            }
        }
    }

    fn begin(&mut self, i: usize, at: f64) {
        let timing = &self.timings[i];
        if let Some(c) = self.states[i].current {
            let refused = match timing.restart {
                Restart::Never => true,
                Restart::WhenNotActive => at < c.end,
                Restart::Always => false,
            };
            // Cada intervalo empieza despues que el anterior.
            if at <= c.begin || refused {
                return;
            }
        }
        let mut end = at + timing.active();
        if !timing.end.is_empty() || timing.end_open {
            let written = timing.end.iter().copied().find(|&e| e > at);
            let asked = self.states[i].ends.iter().copied().filter(|&e| e > at).min_by(f64::total_cmp);
            match written.into_iter().chain(asked).min_by(f64::total_cmp) {
                Some(e) => end = end.min(e),
                // Todos los finales escritos quedaron atras: no hay intervalo.
                None if !timing.end_open => return,
                None => {}
            }
        }
        if let Some(c) = self.states[i].current
            && !c.ended
        {
            self.notify(i, true, at);
        }
        let s = &mut self.states[i];
        s.generation = s.generation.wrapping_add(1);
        s.current = Some(Interval { begin: at, end, generation: s.generation, ended: false });
        let generation = s.generation;
        self.notify(i, false, at);
        self.push(end, Event::Finish(i, generation));
    }

    /// Pide los instantes de quienes dependen del principio o del final de `i`.
    fn notify(&mut self, i: usize, ended: bool, at: f64) {
        for k in 0..self.links[i].len() {
            // Recorrer los enlaces tambien es trabajo, pidan algo o no.
            if !self.spend() {
                return;
            }
            let l = self.links[i][k];
            if l.on_end == ended {
                self.push(at + l.offset, if l.into_end { Event::End(l.to) } else { Event::Begin(l.to) });
            }
        }
    }

    /// El intervalo en curso, o el ultimo, de la animacion `i`.
    pub fn interval(&self, i: usize) -> Option<Interval> {
        self.states[i].current
    }

    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// El siguiente suceso.
    pub fn next(&self) -> Option<f64> {
        self.queue.peek().map(|q| q.0.0)
    }
}
