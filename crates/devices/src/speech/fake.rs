//! Voces de mentira para las pruebas: no suena nada. Lo dicho se apunta y la prueba decide que
//! pasa con cada frase; en el modo automatico empieza, dice su primera palabra y acaba sola.

use sillar_sys_devices::speech::{Event, Playing, Report, Speech, Utterance, Voice};
use std::sync::{Arc, Mutex, PoisonError};

/// Una frase que pidio el navegador.
#[derive(Clone)]
pub struct Said {
    pub utterance: Utterance,
    report: Arc<Mutex<Report>>,
    state: Arc<Mutex<State>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub paused: bool,
    pub muted: bool,
    /// Se solto: ya no suena.
    pub stopped: bool,
}

impl Said {
    pub fn state(&self) -> State {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Como si la voz dijera algo (tambien tarde, ya soltada).
    pub fn report(&self, event: Event) {
        (self.report.lock().unwrap_or_else(PoisonError::into_inner))(event);
    }
}

#[derive(Default)]
struct Inner {
    said: Vec<Said>,
    manual: bool,
}

#[derive(Default, Clone)]
pub struct Fake(Arc<Mutex<Inner>>);

impl std::fmt::Debug for Fake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("voces de mentira")
    }
}

/// Las dos voces que hay en el equipo de mentira.
pub fn voices() -> Vec<Voice> {
    let voice = |name: &str, lang: &str, default| Voice { name: name.into(), lang: lang.into(), default };
    vec![voice("Voz de prueba - Spanish (Spain)", "es-ES", true), voice("Test voice - English (United States)", "en-US", false)]
}

impl Fake {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Uno que solo dice lo que la prueba le mande ([`Fake::said`]).
    pub fn manual() -> Fake {
        let fake = Fake::default();
        fake.lock().manual = true;
        fake
    }

    /// Todo lo pedido, por orden.
    pub fn said(&self) -> Vec<Said> {
        self.lock().said.clone()
    }
}

struct Sounding(Arc<Mutex<State>>);

impl Sounding {
    fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

impl Playing for Sounding {
    fn pause(&self) {
        self.set(|s| s.paused = true);
    }

    fn resume(&self) {
        self.set(|s| s.paused = false);
    }

    fn set_muted(&self, muted: bool) {
        self.set(|s| s.muted = muted);
    }
}

impl Drop for Sounding {
    fn drop(&mut self) {
        self.set(|s| s.stopped = true);
    }
}

impl Speech for Fake {
    fn voices(&self) -> Vec<Voice> {
        voices()
    }

    fn speak(&self, u: &Utterance, muted: bool, report: Report) -> Box<dyn Playing> {
        let state = Arc::new(Mutex::new(State { muted, ..State::default() }));
        let said = Said { utterance: u.clone(), report: Arc::new(Mutex::new(report)), state };
        let manual = {
            let mut s = self.lock();
            s.said.push(said.clone());
            s.manual
        };
        if !manual {
            let length = u.text.encode_utf16().take_while(|c| *c != u16::from(b' ')).count() as u32;
            said.report(Event::Start);
            said.report(Event::Word { index: 0, length });
            said.report(Event::End);
        }
        Box::new(Sounding(said.state))
    }
}
