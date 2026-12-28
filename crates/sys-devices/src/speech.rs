//! Lectura en voz alta con las voces instaladas en el equipo (SAPI). El proveedor esta detras de
//! [`Speech`]; el de Windows es [`system`] y las pruebas ponen otro, que no suena.

use std::sync::Arc;

#[cfg_attr(not(windows), allow(dead_code))]
mod player;
#[cfg(windows)]
mod stream;
#[cfg(windows)]
mod system;

/// Una voz instalada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voice {
    /// El nombre con el que la ensena Windows.
    pub name: String,
    /// Etiqueta BCP 47.
    pub lang: String,
    /// La que Windows usa si no se pide otra.
    pub default: bool,
}

/// Lo que hay que decir.
#[derive(Debug, Clone, PartialEq)]
pub struct Utterance {
    pub text: String,
    /// El nombre de la voz; vacio, la del idioma o la de siempre.
    pub voice: String,
    pub lang: String,
    /// De 0,1 a 10; 1 es lo normal.
    pub rate: f32,
    /// De 0 a 2; 1 es lo normal.
    pub pitch: f32,
    /// De 0 a 1.
    pub volume: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    VoiceUnavailable,
    LanguageUnavailable,
    Synthesis,
}

/// Lo que pasa mientras habla. Las posiciones son unidades UTF-16 del texto pedido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Start,
    Word { index: u32, length: u32 },
    Sentence { index: u32, length: u32 },
    End,
    Failed(Failure),
}

pub type Report = Box<dyn Fn(Event) + Send>;

/// Lo que esta sonando: al soltarlo calla.
pub trait Playing: Send {
    fn pause(&self);
    fn resume(&self);
    /// Sigue hablando sin que se oiga (o vuelve a oirse).
    fn set_muted(&self, muted: bool);
}

pub trait Speech: Send + Sync + std::fmt::Debug {
    /// Las voces instaladas. Puede tardar: no se llama desde el hilo de la interfaz.
    fn voices(&self) -> Vec<Voice>;
    /// Empieza a decir `u` sin esperar, callada si `muted`; `report` recibe lo que pase y acaba
    /// con `End` o `Failed` salvo que se suelte antes (entonces puede llegar o no).
    fn speak(&self, u: &Utterance, muted: bool, report: Report) -> Box<dyn Playing>;
}

/// El aviso de una frase que no puede quedarse sin final: si se suelta sin haber dicho `End` ni
/// `Failed` (el hilo que habla no llego a arrancar, o murio), dice que fallo. Sin eso la cola de
/// todos los documentos esperaria para siempre.
#[cfg_attr(not(windows), allow(dead_code))]
struct Closing {
    report: Report,
    closed: std::cell::Cell<bool>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Closing {
    fn say(&self, event: Event) {
        if matches!(event, Event::End | Event::Failed(_)) {
            self.closed.set(true);
        }
        (self.report)(event);
    }
}

impl Drop for Closing {
    fn drop(&mut self) {
        if !self.closed.get() {
            (self.report)(Event::Failed(Failure::Synthesis));
        }
    }
}

/// Dice una frase con `run` en un hilo de `builder`.
#[cfg_attr(not(windows), allow(dead_code))]
fn on_thread(builder: std::thread::Builder, report: Report, run: impl FnOnce(&Closing) -> Result<(), Failure> + Send + 'static) {
    let closing = Closing { report, closed: Default::default() };
    // Si no arranca, se suelta `closing` y avisa.
    let _ = builder.spawn(move || {
        if let Err(failure) = run(&closing) {
            closing.say(Event::Failed(failure));
        }
    });
}

/// Las voces de Windows.
pub fn system() -> Option<Arc<dyn Speech>> {
    #[cfg(windows)]
    return Some(Arc::new(system::Windows));
    #[cfg(target_os = "linux")]
    return Some(Arc::new(crate::absent::Absent));
    #[cfg(not(any(windows, target_os = "linux")))]
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};
    use std::thread::Builder;

    fn heard(builder: Builder, run: impl FnOnce(&Closing) -> Result<(), Failure> + Send + 'static) -> Vec<Event> {
        let (send, events): (_, Receiver<Event>) = channel();
        on_thread(
            builder,
            Box::new(move |e| {
                let _ = send.send(e);
            }),
            run,
        );
        // Se acaba cuando el hilo suelta el aviso.
        events.iter().collect()
    }

    #[test]
    fn an_utterance_always_gets_its_end() {
        let failed = [Event::Failed(Failure::Synthesis)];
        // Un hilo que no puede arrancar (pide una pila que no cabe: si arrancara, diria `End`) y
        // otro que muere.
        let impossible = Builder::new().stack_size(usize::MAX / 2);
        let spoken = |c: &Closing| {
            c.say(Event::End);
            Ok(())
        };
        assert_eq!(heard(impossible, spoken), failed);
        assert_eq!(heard(Builder::new(), |_| panic!("la voz muere")), failed);
        let cut = |c: &Closing| {
            c.say(Event::Start);
            Ok(())
        };
        assert_eq!(heard(Builder::new(), cut), [Event::Start, Event::Failed(Failure::Synthesis)]);
        let said = |c: &Closing| {
            c.say(Event::Start);
            c.say(Event::End);
            Ok(())
        };
        assert_eq!(heard(Builder::new(), said), [Event::Start, Event::End]);
        assert_eq!(heard(Builder::new(), |_| Err(Failure::VoiceUnavailable)), [Event::Failed(Failure::VoiceUnavailable)]);
    }
}
