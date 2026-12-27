//! Las zonas horarias con nombre que usa un script (`Intl`, `Temporal`): sus cambios de hora los
//! sabe el navegador. El hilo que pregunta espera aqui la respuesta, que le entrega el hilo que
//! lee el canal, y cada zona se pregunta una vez por proceso. El navegador contesta siempre.

use sillar_protocol::ToBrowser;
use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// (Desde cuando en ms UTC, segundos al este de UTC); vacia si el sistema no tiene la zona.
type Rules = Vec<(i64, i32)>;

struct State {
    known: BTreeMap<String, Rules>,
    /// La pregunta en curso y, cuando llega, su respuesta.
    waiting: Option<(u32, Option<Rules>)>,
    next: u32,
    /// El canal se corto: ninguna se contestara.
    closed: bool,
}

struct Zones {
    state: Mutex<State>,
    answered: Condvar,
    /// Una pregunta cada vez: la pagina y sus workers comparten lo aprendido.
    one: Mutex<()>,
}

static ZONES: Zones = Zones::new();

impl Zones {
    const fn new() -> Zones {
        let state = State { known: BTreeMap::new(), waiting: None, next: 0, closed: false };
        Zones { state: Mutex::new(state), answered: Condvar::new(), one: Mutex::new(()) }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Las reglas de `name`; la primera vez las pide con `send` y espera.
    fn ask(&self, name: &str, send: impl FnOnce(u32) -> bool) -> Option<Rules> {
        let _one = self.one.lock().unwrap_or_else(PoisonError::into_inner);
        let request = {
            let mut s = self.lock();
            if let Some(rules) = s.known.get(name) {
                return Some(rules.clone());
            }
            if s.closed {
                return None;
            }
            s.next = s.next.wrapping_add(1);
            // Antes de mandarla: la respuesta no puede llegar sin nadie apuntado.
            s.waiting = Some((s.next, None));
            s.next
        };
        if !send(request) {
            self.lock().waiting = None;
            return None;
        }
        let mut s = self.lock();
        loop {
            if let Some((_, answer)) = &mut s.waiting
                && let Some(rules) = answer.take()
            {
                s.waiting = None;
                s.known.insert(name.to_string(), rules.clone());
                return Some(rules);
            }
            if s.closed {
                return None;
            }
            s = self.answered.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn deliver(&self, request: u32, rules: Rules) {
        if let Some((waited, answer)) = &mut self.lock().waiting
            && *waited == request
        {
            *answer = Some(rules);
            self.answered.notify_all();
        }
    }

    fn close(&self) {
        self.lock().closed = true;
        self.answered.notify_all();
    }
}

/// La fuente de zonas de los motores de JavaScript de este proceso, desde cualquiera de sus hilos.
pub fn rules(name: &str) -> Option<Rules> {
    ZONES.ask(name, |request| super::dialogs::send(&ToBrowser::ZoneRules { request, name: name.into() }))
}

pub fn deliver(request: u32, rules: Rules) {
    ZONES.deliver(request, rules);
}

pub fn disconnected() {
    ZONES.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zone_is_asked_once_and_the_wait_ends_with_the_channel() {
        let zones = Zones::new();
        let madrid = vec![(0, 3_600)];
        // La respuesta que llega mientras se manda, y una de otra pregunta.
        let got = zones.ask("Europe/Madrid", |request| {
            zones.deliver(request + 1, vec![(0, 1)]);
            zones.deliver(request, madrid.clone());
            true
        });
        assert_eq!(got, Some(madrid.clone()));
        assert_eq!(zones.ask("Europe/Madrid", |_| panic!("ya se sabe")), Some(madrid));
        assert_eq!(zones.ask("Europe/Paris", |_| false), None);
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| zones.ask("Europe/Rome", |_| true));
            while zones.lock().waiting.is_none() {
                std::thread::yield_now();
            }
            zones.close();
            assert_eq!(waiting.join().unwrap(), None);
        });
        assert_eq!(zones.ask("Europe/Lisbon", |_| panic!("sin canal")), None);
    }
}
