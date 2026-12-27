//! Lectura en voz alta: la cola de frases de todos los documentos, que suena de una en una, y la
//! lista de voces. Como Chrome: hace falta que el usuario haya tocado la pagina, y cada documento
//! solo manda en lo suyo (salvo `cancel`, que quita una pausa ajena). Mientras una frase esta en
//! pausa las demas esperan, como en Chrome.

#[cfg(any(test, feature = "pruebas"))]
pub mod fake;
#[cfg(test)]
mod tests;

use sillar_protocol::devices::{DeviceEvent, SpeechError, SpeechMark, VoiceInfo};
use sillar_protocol::{DocumentId, PageId};
use sillar_sys_devices::speech::Playing;
pub use sillar_sys_devices::speech::{Event, Failure, Speech, Utterance, Voice};
use std::collections::VecDeque;
use std::sync::Arc;

/// Lo que hay que mandar a un renderer: su proceso, su pagina, su documento y la novedad.
pub type Out = (u32, PageId, DocumentId, DeviceEvent);

/// Frases en espera de un documento y de todos, y unidades UTF-16 de una (como Chrome).
const MAX_PER_PAGE: usize = 256;
const MAX_QUEUED: usize = 1024;
pub const MAX_TEXT: usize = 32_767;
/// Bytes del nombre de una voz o de un idioma: mas largos no son de ninguna.
const MAX_NAME: usize = 256;

/// Lo que dice un hilo: las voces, o algo de la frase que suena.
#[derive(Debug)]
pub enum Said {
    Voices(Vec<Voice>),
    Event { generation: u64, event: Event },
}

struct Item {
    host: u32,
    page: PageId,
    doc: DocumentId,
    id: u32,
    utterance: Utterance,
}

struct Current {
    item: Item,
    playing: Box<dyn Playing>,
    generation: u64,
    started: bool,
    muted: bool,
}

#[derive(Default)]
pub struct Speaking {
    queue: VecDeque<Item>,
    current: Option<Current>,
    generation: u64,
    /// Los documentos que han pedido pausa: lo suyo no suena.
    paused: Vec<(PageId, DocumentId)>,
    voices: Option<Vec<Voice>>,
    /// Quienes esperan la lista mientras un hilo la lee.
    asking: Vec<(u32, PageId, DocumentId)>,
    reading: bool,
    /// La pagina de la que se dijo que suena.
    shown: Option<PageId>,
    out: Vec<Out>,
}

/// Las voces que se estan leyendo: si el hilo no arranca o muere, al soltarlo dice que no hay, para
/// que se puedan volver a pedir.
struct Listing<R: Fn(Said)>(Option<R>);

impl<R: Fn(Said)> Listing<R> {
    fn done(&mut self, voices: Vec<Voice>) {
        if let Some(report) = self.0.take() {
            report(Said::Voices(voices));
        }
    }
}

impl<R: Fn(Said)> Drop for Listing<R> {
    fn drop(&mut self) {
        self.done(Vec::new());
    }
}

/// Lee las voces en un hilo de `builder`.
fn read_voices(builder: std::thread::Builder, speech: Arc<dyn Speech>, report: impl Fn(Said) + Send + 'static) {
    let mut listing = Listing(Some(report));
    let _ = builder.spawn(move || listing.done(speech.voices()));
}

fn info(v: &Voice) -> VoiceInfo {
    VoiceInfo { name: v.name.clone(), lang: v.lang.clone(), default: v.default }
}

fn spoke(item: &Item, mark: SpeechMark, index: u32, length: u32) -> Out {
    (item.host, item.page, item.doc, DeviceEvent::Spoke { id: item.id, mark, index, length })
}

fn failed(item: &Item, error: SpeechError) -> Out {
    (item.host, item.page, item.doc, DeviceEvent::SpeechFailed { id: item.id, error })
}

impl Speaking {
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty() && self.current.is_none() && self.paused.is_empty() && self.asking.is_empty()
    }

    pub fn take_out(&mut self) -> Vec<Out> {
        std::mem::take(&mut self.out)
    }

    /// El documento quiere la lista de voces.
    pub fn list(&mut self, host: u32, page: PageId, doc: DocumentId) {
        if let Some(voices) = &self.voices {
            self.out.push((host, page, doc, DeviceEvent::Voices { voices: voices.iter().map(info).collect() }));
        } else if self.asking.len() < MAX_QUEUED && !self.asking.contains(&(host, page, doc)) {
            self.asking.push((host, page, doc));
        }
    }

    /// Una frase nueva; `allowed`, el usuario toco ese documento.
    pub fn speak(&mut self, host: u32, page: PageId, doc: DocumentId, id: u32, utterance: Utterance, allowed: bool) {
        let item = Item { host, page, doc, id, utterance };
        let error = if !allowed {
            Some(SpeechError::NotAllowed)
        } else if item.utterance.text.encode_utf16().count() > MAX_TEXT {
            Some(SpeechError::TextTooLong)
        } else if item.utterance.voice.len() > MAX_NAME {
            Some(SpeechError::VoiceUnavailable)
        } else if item.utterance.lang.len() > MAX_NAME {
            Some(SpeechError::LanguageUnavailable)
        } else if self.queue.len() >= MAX_QUEUED || self.queue.iter().filter(|i| i.page == page).count() >= MAX_PER_PAGE {
            Some(SpeechError::SynthesisFailed)
        } else {
            None
        };
        match error {
            Some(e) => self.out.push(failed(&item, e)),
            None => self.queue.push_back(item),
        }
    }

    /// `cancel()`: lo que suena se interrumpe y lo que espera se cancela, lo de ese documento. Como
    /// Chrome, tambien quita su pausa, y si la frase en curso es de otro y esta en pausa, lo de ese
    /// otro tambien: su pausa no puede dejar mudos a todos.
    pub fn cancel(&mut self, page: PageId, doc: DocumentId) {
        let held = self.current.as_ref().map(|c| (c.item.page, c.item.doc)).filter(|&other| other != (page, doc) && self.paused.contains(&other));
        if let Some((page, doc)) = held {
            self.drop_all(page, doc);
        }
        self.drop_all(page, doc);
    }

    fn drop_all(&mut self, page: PageId, doc: DocumentId) {
        self.paused.retain(|&p| p != (page, doc));
        if let Some(c) = self.current.take_if(|c| c.item.page == page && c.item.doc == doc) {
            self.out.push(failed(&c.item, SpeechError::Interrupted));
        }
        let out = &mut self.out;
        self.queue.retain(|i| {
            let mine = i.page == page && i.doc == doc;
            if mine {
                out.push(failed(i, SpeechError::Canceled));
            }
            !mine
        });
    }

    pub fn pause(&mut self, page: PageId, doc: DocumentId, on: bool) {
        if self.paused.contains(&(page, doc)) == on {
            return;
        }
        self.paused.retain(|&p| p != (page, doc));
        if on && self.paused.len() < MAX_QUEUED {
            self.paused.push((page, doc));
        }
        if let Some(c) = self.current.as_ref().filter(|c| c.item.page == page && c.item.doc == doc) {
            if on {
                c.playing.pause();
            } else {
                c.playing.resume();
            }
            self.out.push(spoke(&c.item, if on { SpeechMark::Pause } else { SpeechMark::Resume }, 0, 0));
        }
    }

    /// Quita, sin avisarles, lo de los documentos que no cumplan `keep`.
    pub fn retain(&mut self, keep: impl Fn(u32, PageId) -> bool) {
        self.current.take_if(|c| !keep(c.item.host, c.item.page));
        self.queue.retain(|i| keep(i.host, i.page));
        self.asking.retain(|a| keep(a.0, a.1));
        self.paused.retain(|p| keep(0, p.0));
    }

    /// Lo que dice un hilo.
    pub fn said(&mut self, said: Said) {
        match said {
            Said::Voices(voices) => {
                self.reading = false;
                let list: Vec<VoiceInfo> = voices.iter().map(info).collect();
                // Una lista vacia (quiza no se pudo leer) no se guarda: se volvera a leer.
                self.voices = Some(voices).filter(|v| !v.is_empty());
                for (host, page, doc) in std::mem::take(&mut self.asking) {
                    self.out.push((host, page, doc, DeviceEvent::Voices { voices: list.clone() }));
                }
            }
            Said::Event { generation, event } => {
                let Some(c) = self.current.as_mut().filter(|c| c.generation == generation) else { return };
                match event {
                    Event::Start => {
                        if !std::mem::replace(&mut c.started, true) {
                            self.out.push(spoke(&c.item, SpeechMark::Start, 0, 0));
                        }
                    }
                    Event::Word { index, length } => self.out.push(spoke(&c.item, SpeechMark::Word, index, length)),
                    Event::Sentence { index, length } => self.out.push(spoke(&c.item, SpeechMark::Sentence, index, length)),
                    Event::End => {
                        let length = c.item.utterance.text.encode_utf16().count() as u32;
                        self.out.push(spoke(&c.item, SpeechMark::End, length, 0));
                        self.current = None;
                    }
                    Event::Failed(f) => {
                        let error = match f {
                            Failure::VoiceUnavailable => SpeechError::VoiceUnavailable,
                            Failure::LanguageUnavailable => SpeechError::LanguageUnavailable,
                            Failure::Synthesis => SpeechError::SynthesisFailed,
                        };
                        self.out.push(failed(&c.item, error));
                        self.current = None;
                    }
                }
            }
        }
    }

    /// Si cambio que pagina suena: la de antes y la de ahora. Una frase en pausa no suena.
    pub fn sounding_changed(&mut self) -> Option<(Option<PageId>, Option<PageId>)> {
        let now = self.current.as_ref().filter(|c| !self.paused.contains(&(c.item.page, c.item.doc))).map(|c| c.item.page);
        (now != self.shown).then(|| (std::mem::replace(&mut self.shown, now), now))
    }

    /// Lee las voces si alguien las espera, calla o deja oir lo que suena segun `muted` (la pestana
    /// silenciada) y, si no suena nada, empieza la primera frase de un documento sin pausa.
    /// `report` recibe, tambien desde otros hilos, lo que pase.
    pub fn update(&mut self, speech: &Arc<dyn Speech>, muted: &dyn Fn(PageId) -> bool, report: impl Fn(Said) + Clone + Send + 'static) {
        if !self.asking.is_empty() && !self.reading {
            self.reading = true;
            read_voices(std::thread::Builder::new().name("sillar-voces".into()), speech.clone(), report.clone());
        }
        if let Some(c) = &mut self.current {
            let quiet = muted(c.item.page);
            if quiet != c.muted {
                c.muted = quiet;
                c.playing.set_muted(quiet);
            }
            return;
        }
        let Some(at) = self.queue.iter().position(|i| !self.paused.contains(&(i.page, i.doc))) else { return };
        let Some(item) = self.queue.remove(at) else { return };
        self.generation += 1;
        let generation = self.generation;
        let muted = muted(item.page);
        let playing = speech.speak(&item.utterance, muted, Box::new(move |event| report(Said::Event { generation, event })));
        self.current = Some(Current { item, playing, generation, started: false, muted });
    }
}
