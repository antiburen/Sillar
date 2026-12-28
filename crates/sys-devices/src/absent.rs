//! Linux: todavia no se lee la ubicacion, los mandos ni las voces. Las paginas tienen lo que dice la
//! norma, y se les contesta que no hay.

use crate::{gamepad, location, speech};

#[derive(Debug)]
pub(crate) struct Absent;

struct Nothing;

impl location::Subscription for Nothing {}

impl speech::Playing for Nothing {
    fn pause(&self) {}
    fn resume(&self) {}
    fn set_muted(&self, _muted: bool) {}
}

impl location::Provider for Absent {
    fn watch(&self, _high_accuracy: bool, report: location::Report) -> Box<dyn location::Subscription> {
        report(Err(location::Failure::Unavailable));
        Box::new(Nothing)
    }
}

impl gamepad::Pads for Absent {
    fn read(&self, _slot: usize) -> Option<gamepad::Pad> {
        None
    }

    fn rumble(&self, _slot: usize, _strong: u16, _weak: u16) {}
}

impl speech::Speech for Absent {
    fn voices(&self) -> Vec<speech::Voice> {
        Vec::new()
    }

    fn speak(&self, _u: &speech::Utterance, _muted: bool, report: speech::Report) -> Box<dyn speech::Playing> {
        report(speech::Event::Failed(speech::Failure::LanguageUnavailable));
        Box::new(Nothing)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    /// Lo que hay en Linux existe y dice que no hay nada.
    #[test]
    fn what_is_not_read_yet_says_there_is_none() {
        let (said, hears) = mpsc::channel();
        let provider = crate::location::system().unwrap();
        let _watch = provider.watch(true, Box::new(move |result| said.send(result).unwrap()));
        assert_eq!(hears.try_recv().unwrap(), Err(crate::location::Failure::Unavailable));
        assert_eq!(crate::gamepad::system().unwrap().read(0), None);
        let voices = crate::speech::system().unwrap();
        assert_eq!(voices.voices(), []);
        let (said, hears) = mpsc::channel();
        let u = crate::speech::Utterance { text: "a".into(), voice: String::new(), lang: String::new(), rate: 1.0, pitch: 1.0, volume: 1.0 };
        let _playing = voices.speak(&u, false, Box::new(move |event| said.send(event).unwrap()));
        assert_eq!(hears.try_recv().unwrap(), crate::speech::Event::Failed(crate::speech::Failure::LanguageUnavailable));
    }
}
