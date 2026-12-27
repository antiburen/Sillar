//! La prioridad del hilo de un `AudioWorklet` en tiempo real. Con prioridad normal, el equipo
//! cargado deja huecos en el sonido; pero en ese hilo corre codigo de la pagina. Va a la prioridad
//! mas alta de su clase (no la de tiempo real) y sin ahorro de energia **solo mientras cumple**:
//! un `process` mas largo que `SLOW_CALL`, `LATE_STREAK` cuantos seguidos fuera de plazo o mas de
//! `DEMOTE_BUSY` de un nucleo durante una ventana lo devuelven a la normal, y vuelve tras un rato
//! cumpliendo que se dobla cada vez. Un vigilante por proceso corta la prioridad en mitad de una
//! llamada que no acaba. Como mucho `cap` hilos a la vez la tienen.

use sillar_sys::process::ThreadBoost;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Codigo de la pagina que lleve mas que esto sin volver pierde la prioridad en el acto (la mitad
/// del adelanto con que se calcula el sonido).
const SLOW_CALL: Duration = Duration::from_millis(25);
/// Cuantos seguidos cuyos procesadores tardan mas que lo que suenan.
const LATE_STREAK: u32 = 4;
const WINDOW: Duration = Duration::from_secs(1);
/// Parte de la ventana ocupada con la que se pierde la prioridad y por debajo de la cual se cumple.
const DEMOTE_BUSY: f64 = 0.75;
const PROMOTE_BUSY: f64 = 0.5;
/// Ventanas cumpliendo para volver a subir: la primera vez, y como mucho.
const FIRST_WAIT: u32 = 5;
const LONGEST_WAIT: u32 = 60;
/// Cada cuanto mira el vigilante mientras alguien calcula.
const WATCH_EVERY: Duration = Duration::from_millis(10);

/// Las cuentas, sin reloj: quien las lleva dice que hora es y cuanto tardo cada cosa.
#[derive(Debug, Default)]
struct Policy {
    quantum: Duration,
    frame: Option<u64>,
    spent: Duration,
    late: u32,
    window: Option<Duration>,
    busy: Duration,
    penalized: bool,
    /// En la ventana abierta hubo una falta.
    dirty: bool,
    good: u32,
    wait: u32,
}

impl Policy {
    fn new(quantum: Duration) -> Policy {
        Policy { quantum, ..Policy::default() }
    }

    /// Si el hilo merece la prioridad.
    fn deserves(&self) -> bool {
        !self.penalized
    }

    fn demote(&mut self) {
        if !self.penalized {
            self.wait = (self.wait * 2).clamp(FIRST_WAIT, LONGEST_WAIT);
            self.penalized = true;
        }
        self.good = 0;
        self.late = 0;
        self.dirty = true;
    }

    /// Un `process` del cuanto que empieza en `frame`.
    fn call(&mut self, frame: u64, took: Duration) {
        if self.frame != Some(frame) {
            // El cuanto anterior cumplio: se rompe la racha.
            if self.spent <= self.quantum {
                self.late = 0;
            }
            self.frame = Some(frame);
            self.spent = Duration::ZERO;
        }
        let was_late = self.spent > self.quantum;
        self.spent += took;
        if !was_late && self.spent > self.quantum {
            self.late += 1;
        }
        if took > SLOW_CALL || self.late >= LATE_STREAK {
            self.demote();
        }
    }

    /// El hilo estuvo ocupado `busy` y son las `now`.
    fn busy(&mut self, busy: Duration, now: Duration) {
        let start = *self.window.get_or_insert(now.saturating_sub(busy));
        self.busy += busy;
        let elapsed = now.saturating_sub(start);
        if elapsed < WINDOW {
            return;
        }
        let share = self.busy.as_secs_f64() / elapsed.as_secs_f64();
        self.window = Some(now);
        self.busy = Duration::ZERO;
        if share > DEMOTE_BUSY {
            self.demote();
        } else if share >= PROMOTE_BUSY || self.dirty {
            self.good = 0;
        } else if self.penalized {
            self.good += 1;
            self.penalized = self.good < self.wait;
        }
        self.dirty = false;
    }
}

/// Cuantos hilos a la vez pueden tenerla en un proceso de una maquina con `cores` nucleos.
fn cap(cores: usize) -> usize {
    if cores <= 4 { 1 } else { 2 }
}

/// Un hilo con la prioridad alta, visto por el vigilante.
struct Watched {
    id: u64,
    boost: Arc<ThreadBoost>,
    /// Desde cuando corre codigo de la pagina.
    since: Option<Instant>,
    /// El vigilante lo bajo durante esa llamada.
    cut: bool,
}

#[derive(Default)]
struct Watch {
    threads: Vec<Watched>,
    next: u64,
    /// Hay un hilo vigilante.
    running: bool,
    /// El vigilante duerme hasta que alguien lo despierte.
    idle: bool,
    /// Alguien empezo a calcular desde la ultima vez que miro.
    active: bool,
}

static WATCH: Mutex<Watch> = Mutex::new(Watch { threads: Vec::new(), next: 0, running: false, idle: false, active: false });
static WAKE: Condvar = Condvar::new();

fn watch() -> MutexGuard<'static, Watch> {
    WATCH.lock().unwrap_or_else(PoisonError::into_inner)
}

/// El vigilante: corta la prioridad de quien lleva demasiado dentro de una llamada. Existe solo
/// mientras hay hilos subidos, y sin nadie calculando no se despierta.
fn guard() {
    // A la misma prioridad que vigila: aunque los vigilados llenen los nucleos, le toca turno.
    if let Ok(own) = ThreadBoost::current() {
        let _ = own.raise();
    }
    let mut w = watch();
    loop {
        if w.threads.is_empty() {
            w.running = false;
            return;
        }
        let mut busy = std::mem::take(&mut w.active);
        for t in &mut w.threads {
            let Some(since) = t.since else { continue };
            busy = true;
            if !t.cut && since.elapsed() > SLOW_CALL && t.boost.lower().is_ok() {
                t.cut = true;
            }
        }
        w = if busy {
            WAKE.wait_timeout(w, WATCH_EVERY).unwrap_or_else(PoisonError::into_inner).0
        } else {
            w.idle = true;
            WAKE.wait(w).unwrap_or_else(PoisonError::into_inner)
        };
        w.idle = false;
    }
}

/// Un sitio entre los `cap` del proceso, con el hilo subido; al soltarlo vuelve a la normal.
struct Raised {
    id: u64,
    boost: Arc<ThreadBoost>,
}

impl Raised {
    /// `None` si no queda sitio o el sistema no deja.
    fn claim() -> Option<Raised> {
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let mut w = watch();
        if w.threads.len() >= cap(cores) {
            return None;
        }
        let boost = Arc::new(ThreadBoost::current().ok()?);
        if !w.running {
            std::thread::Builder::new().name("sillar-worklet-guard".into()).spawn(guard).ok()?;
            w.running = true;
        }
        boost.raise().ok()?;
        w.next += 1;
        let id = w.next;
        w.threads.push(Watched { id, boost: boost.clone(), since: None, cut: false });
        Some(Raised { id, boost })
    }

    fn begin(&self) {
        let mut w = watch();
        w.active = true;
        let wake = std::mem::take(&mut w.idle);
        if let Some(t) = w.threads.iter_mut().find(|t| t.id == self.id) {
            t.since = Some(Instant::now());
        }
        drop(w);
        if wake {
            WAKE.notify_all();
        }
    }

    /// Acaba la llamada; si el vigilante lo bajo, lo vuelve a subir.
    fn end(&self) {
        let mut w = watch();
        if let Some(t) = w.threads.iter_mut().find(|t| t.id == self.id) {
            t.since = None;
            if std::mem::take(&mut t.cut) {
                let _ = self.boost.raise();
            }
        }
    }
}

impl Drop for Raised {
    fn drop(&mut self) {
        watch().threads.retain(|t| t.id != self.id);
        let _ = self.boost.lower();
        WAKE.notify_all();
    }
}

/// La prioridad del hilo de un worklet: la lleva el propio hilo.
pub(crate) struct Priority {
    policy: Policy,
    raised: Option<Raised>,
    epoch: Instant,
    /// Codigo de la pagina fuera de `process` que aun no se ha contado.
    other: Duration,
}

impl Priority {
    pub(crate) fn new(quantum: Duration) -> Priority {
        Priority { policy: Policy::new(quantum), raised: None, epoch: Instant::now(), other: Duration::ZERO }
    }

    /// Empieza codigo de la pagina: desde aqui lo mira el vigilante.
    pub(crate) fn begin(&self) -> Instant {
        if let Some(r) = &self.raised {
            r.begin();
        }
        Instant::now()
    }

    fn leave(&self, began: Instant) -> Duration {
        let took = began.elapsed();
        if let Some(r) = &self.raised {
            r.end();
        }
        took
    }

    /// Acaba lo que no es `process`: modulos, constructores y mensajes. Tardar no se castiga (se
    /// corta la prioridad mientras dura), pero su tiempo cuenta como ocupado.
    pub(crate) fn end(&mut self, began: Instant) {
        self.other += self.leave(began);
    }

    /// Un `process` del cuanto que empieza en `frame`.
    pub(crate) fn process<R>(&mut self, frame: u64, f: impl FnOnce() -> R) -> R {
        let began = self.begin();
        let out = f();
        let took = self.leave(began);
        self.policy.call(frame, took);
        if !self.policy.deserves() {
            self.raised = None;
        }
        out
    }

    /// Tras una vuelta de sonido que ocupo `took`; `running` si hay sonido en tiempo real que
    /// calcular.
    pub(crate) fn rendered(&mut self, running: bool, took: Duration) {
        let busy = took + std::mem::take(&mut self.other);
        self.policy.busy(busy, self.epoch.elapsed());
        match (running && self.policy.deserves(), &self.raised) {
            (true, None) => self.raised = Raised::claim(),
            (false, Some(_)) => self.raised = None,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUANTUM: Duration = Duration::from_micros(2666);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Una politica con la ventana abierta y un reloj que avanza a ventanas.
    struct Run(Policy, Duration);

    impl Run {
        fn new() -> Run {
            let mut p = Policy::new(QUANTUM);
            p.busy(Duration::ZERO, ms(0));
            Run(p, ms(0))
        }
        /// Pasa una ventana con el hilo ocupado la parte `share`.
        fn second(&mut self, share: f64) {
            self.1 += WINDOW;
            self.0.busy(WINDOW.mul_f64(share), self.1);
        }
        /// Cuantas ventanas tranquilas hasta que vuelve a merecerla.
        fn waits(&mut self) -> u32 {
            let mut n = 0;
            while !self.0.deserves() {
                self.second(0.1);
                n += 1;
                assert!(n <= 100);
            }
            n
        }
    }

    #[test]
    fn a_slow_call_loses_the_priority_and_each_time_it_takes_longer_to_return() {
        let mut r = Run::new();
        r.0.call(0, SLOW_CALL);
        assert!(r.0.deserves());
        let mut waited = Vec::new();
        for i in 1..=6 {
            r.0.call(i * 128, SLOW_CALL + ms(1));
            assert!(!r.0.deserves());
            // La ventana de la falta no cuenta como cumplida.
            r.second(0.1);
            waited.push(r.waits());
        }
        assert_eq!(waited, [5, 10, 20, 40, 60, 60]);
    }

    #[test]
    fn four_late_quanta_in_a_row_lose_it() {
        let mut r = Run::new();
        let late = QUANTUM + Duration::from_micros(100);
        for i in 0..3 {
            r.0.call(i * 128, late);
        }
        // Uno a tiempo rompe la racha.
        r.0.call(3 * 128, ms(1));
        for i in 4..7 {
            r.0.call(i * 128, late);
            assert!(r.0.deserves(), "{i}");
        }
        r.0.call(7 * 128, late);
        assert!(!r.0.deserves());
        // Dos procesadores del mismo cuanto suman, y ese cuanto cuenta una vez.
        let mut r = Run::new();
        for i in 0..3 {
            r.0.call(i * 128, ms(2));
            r.0.call(i * 128, ms(2));
            r.0.call(i * 128, ms(2));
            assert!(r.0.deserves(), "{i}");
        }
        r.0.call(3 * 128, ms(2));
        assert!(r.0.deserves());
        r.0.call(3 * 128, ms(2));
        assert!(!r.0.deserves());
    }

    #[test]
    fn using_most_of_a_core_loses_it_and_half_of_it_does_not_earn_it_back() {
        let mut r = Run::new();
        r.second(0.74);
        assert!(r.0.deserves());
        r.second(0.76);
        assert!(!r.0.deserves());
        r.second(0.1);
        for _ in 0..4 {
            r.second(0.1);
        }
        assert!(r.0.deserves());
        r.second(0.8);
        r.second(0.1);
        for _ in 0..8 {
            r.second(0.1);
        }
        // Una ventana a medias vuelve a empezar la cuenta.
        r.second(0.6);
        assert!(!r.0.deserves());
        assert_eq!(r.waits(), 10);
    }

    /// Espera a que `ready` se cumpla; el plazo solo corta un cuelgue.
    #[cfg(windows)]
    fn until(ready: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !ready() {
            assert!(Instant::now() < end);
            std::thread::sleep(ms(1));
        }
    }

    /// Los sitios y el vigilante son del proceso: todo lo que los usa va en esta prueba.
    /// En Linux subir la prioridad pide privilegios: sin ellos no hay ningun hilo que vigilar.
    #[test]
    #[cfg(windows)]
    fn the_watchdog_cuts_a_call_that_does_not_end_and_few_threads_are_raised() {
        assert_eq!([cap(2), cap(4), cap(5), cap(64)], [1, 1, 2, 2]);
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        // Todos de este hilo, que es lo que cuenta aqui: el numero de sitios.
        let slots: Vec<Raised> = std::iter::from_fn(Raised::claim).take(8).collect();
        assert_eq!(slots.len(), cap(cores));
        drop(slots);
        let one = Raised::claim().unwrap();
        assert!(one.boost.raised().unwrap());
        one.begin();
        until(|| !one.boost.raised().unwrap());
        one.end();
        assert!(one.boost.raised().unwrap());
        let boost = one.boost.clone();
        drop(one);
        assert!(!boost.raised().unwrap());
        // Sin hilos subidos no queda vigilante.
        until(|| !watch().running);

        let mut p = Priority::new(QUANTUM);
        p.rendered(false, ms(0));
        assert!(p.raised.is_none());
        p.rendered(true, ms(0));
        let boost = p.raised.as_ref().unwrap().boost.clone();
        // Sin sonido que calcular la suelta.
        p.rendered(false, ms(0));
        assert!(p.raised.is_none() && !boost.raised().unwrap());
        p.rendered(true, ms(0));
        // Lo demas de la pagina que tarda se corta mientras dura y no se castiga.
        let began = p.begin();
        until(|| !boost_of(&p).raised().unwrap());
        p.end(began);
        assert!(boost_of(&p).raised().unwrap());
        let boost = boost_of(&p);
        // Un `process` que tarda la pierde y no la recupera a la vuelta.
        p.process(0, || std::thread::sleep(SLOW_CALL + ms(1)));
        assert!(p.raised.is_none() && !boost.raised().unwrap());
        p.rendered(true, ms(0));
        assert!(p.raised.is_none());
    }

    #[cfg(windows)]
    fn boost_of(p: &Priority) -> Arc<ThreadBoost> {
        p.raised.as_ref().unwrap().boost.clone()
    }
}
