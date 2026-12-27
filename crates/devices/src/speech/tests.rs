use super::fake::Fake;
use super::*;
use sillar_sys_devices::speech::{Playing, Speech};
use std::sync::mpsc::channel;
use std::time::Duration;

fn bench() -> (Speaking, Fake, Arc<dyn Speech>) {
    let fake = Fake::manual();
    (Speaking::default(), fake.clone(), Arc::new(fake))
}

/// `update` y, despues, lo que las voces hayan dicho ya.
fn run(s: &mut Speaking, speech: &Arc<dyn Speech>) -> Vec<Out> {
    let (send, heard) = channel();
    let report = move |said| {
        let _ = send.send(said);
    };
    s.update(speech, &|_| false, report);
    for said in heard.try_iter() {
        s.said(said);
    }
    s.take_out()
}

fn say(text: &str) -> Utterance {
    Utterance { text: text.into(), voice: String::new(), lang: String::new(), rate: 1.0, pitch: 1.0, volume: 1.0 }
}

fn marks(out: &[Out]) -> Vec<(PageId, String)> {
    out.iter()
        .map(|(_, page, _, e)| {
            let what = match e {
                DeviceEvent::Spoke { id, mark, .. } => format!("{id} {mark:?}"),
                DeviceEvent::SpeechFailed { id, error } => format!("{id} {error:?}"),
                other => format!("{other:?}"),
            };
            (*page, what)
        })
        .collect()
}

#[test]
fn one_utterance_sounds_at_a_time_and_only_after_the_user_touched_the_page() {
    let (mut s, fake, speech) = bench();
    s.speak(1, 1, 1, 1, say("no"), false);
    assert_eq!(marks(&run(&mut s, &speech)), [(1, "1 NotAllowed".into())]);
    assert!(fake.said().is_empty());
    s.speak(1, 1, 1, 2, say("uno"), true);
    s.speak(2, 2, 1, 1, say("dos"), true);
    let (send, heard) = channel();
    let report = move |said| {
        let _ = send.send(said);
    };
    s.update(&speech, &|_| false, report.clone());
    s.update(&speech, &|_| false, report.clone());
    assert_eq!(fake.said().len(), 1);
    fake.said()[0].report(Event::Start);
    fake.said()[0].report(Event::Word { index: 0, length: 3 });
    fake.said()[0].report(Event::End);
    for said in heard.try_iter() {
        s.said(said);
    }
    assert_eq!(marks(&s.take_out()), [(1, "2 Start".into()), (1, "2 Word".into()), (1, "2 End".into())]);
    assert!(fake.said()[0].state().stopped);
    s.update(&speech, &|_| false, report);
    assert_eq!(fake.said().iter().map(|x| x.utterance.text.clone()).collect::<Vec<_>>(), ["uno", "dos"]);
    // Lo que diga tarde la anterior no es de la que suena.
    fake.said()[0].report(Event::End);
    for said in heard.try_iter() {
        s.said(said);
    }
    assert!(s.take_out().is_empty());
}

#[test]
fn a_document_only_commands_its_own_utterances() {
    let (mut s, fake, speech) = bench();
    s.speak(1, 1, 1, 1, say("uno"), true);
    s.speak(1, 1, 1, 2, say("dos"), true);
    s.speak(2, 2, 1, 1, say("tres"), true);
    run(&mut s, &speech);
    // Otro documento no pausa ni calla lo ajeno.
    s.pause(2, 1, true);
    assert!(!fake.said()[0].state().paused);
    s.pause(1, 1, true);
    s.pause(1, 1, true);
    assert!(fake.said()[0].state().paused);
    assert_eq!(marks(&s.take_out()), [(1, "1 Pause".into())]);
    s.pause(1, 1, false);
    s.pause(2, 1, false);
    assert!(!fake.said()[0].state().paused);
    s.take_out();
    s.cancel(1, 1);
    assert_eq!(marks(&s.take_out()), [(1, "1 Interrupted".into()), (1, "2 Canceled".into())]);
    assert!(fake.said()[0].state().stopped);
    run(&mut s, &speech);
    assert_eq!(fake.said()[1].utterance.text, "tres");
    // El documento que se va calla sin avisos.
    s.retain(|_, page| page != 2);
    assert!(fake.said()[1].state().stopped);
    assert!(s.take_out().is_empty() && s.is_empty());
}

#[test]
fn a_paused_document_waits_and_limits_hold() {
    let (mut s, fake, speech) = bench();
    s.pause(1, 1, true);
    s.speak(1, 1, 1, 1, say("uno"), true);
    run(&mut s, &speech);
    assert!(fake.said().is_empty());
    s.pause(1, 1, false);
    run(&mut s, &speech);
    assert_eq!(fake.said().len(), 1);
    // `cancel` quita la pausa.
    s.pause(1, 1, true);
    s.cancel(1, 1);
    s.speak(1, 1, 1, 9, say("otra"), true);
    run(&mut s, &speech);
    assert_eq!(fake.said().len(), 2);
    s.cancel(1, 1);
    s.take_out();
    s.speak(1, 1, 1, 2, say(&"a".repeat(MAX_TEXT + 1)), true);
    assert_eq!(marks(&s.take_out()), [(1, "2 TextTooLong".into())]);
    for id in 0..MAX_PER_PAGE as u32 {
        s.speak(1, 1, 1, 10 + id, say("x"), true);
    }
    assert!(s.take_out().is_empty());
    s.speak(1, 1, 1, 3, say("x"), true);
    assert_eq!(marks(&s.take_out()), [(1, "3 SynthesisFailed".into())]);
}

#[test]
fn the_voices_are_read_once_and_told_to_who_asked() {
    let (mut s, _, speech) = bench();
    s.list(1, 1, 1);
    s.list(2, 2, 1);
    let (send, heard) = channel();
    s.update(&speech, &|_| false, move |said| {
        let _ = send.send(said);
    });
    s.said(heard.recv_timeout(Duration::from_secs(60)).unwrap());
    let out = s.take_out();
    assert_eq!(out.len(), 2);
    assert!(matches!(&out[0].3, DeviceEvent::Voices { voices } if voices.len() == 2 && voices[0].default));
    s.list(1, 1, 1);
    assert_eq!(s.take_out().len(), 1);
}

#[test]
fn a_foreign_pause_holds_the_others_until_they_cancel() {
    let (mut s, fake, speech) = bench();
    s.speak(1, 1, 1, 1, say("uno"), true);
    s.speak(1, 1, 1, 2, say("dos"), true);
    run(&mut s, &speech);
    s.pause(1, 1, true);
    // Como en Chrome, la pausa retiene a los demas.
    s.speak(2, 2, 1, 1, say("tres"), true);
    run(&mut s, &speech);
    s.pause(2, 1, false);
    run(&mut s, &speech);
    assert_eq!(fake.said().len(), 1);
    assert!(fake.said()[0].state().paused);
    s.take_out();
    // Y, como en Chrome, `cancel` desde otro documento la quita.
    s.cancel(2, 1);
    assert_eq!(marks(&s.take_out()), [(1, "1 Interrupted".into()), (1, "2 Canceled".into()), (2, "1 Canceled".into())]);
    assert!(fake.said()[0].state().stopped);
    s.speak(2, 2, 1, 2, say("cuatro"), true);
    run(&mut s, &speech);
    assert_eq!(fake.said()[1].utterance.text, "cuatro");
    // Una que suena no la quita otro.
    s.cancel(1, 1);
    assert!(!fake.said()[1].state().stopped);
}

#[test]
fn a_muted_tab_speaks_in_silence_and_a_paused_utterance_does_not_sound() {
    let (mut s, fake, speech) = bench();
    s.speak(1, 1, 1, 1, say("uno"), true);
    s.speak(1, 1, 1, 2, say("dos"), true);
    let (send, heard) = channel();
    let report = move |said| {
        let _ = send.send(said);
    };
    s.update(&speech, &|_| false, report.clone());
    assert_eq!(s.sounding_changed(), Some((None, Some(1))));
    assert_eq!(s.sounding_changed(), None);
    assert!(!fake.said()[0].state().muted);
    s.update(&speech, &|page| page == 1, report.clone());
    assert!(fake.said()[0].state().muted);
    s.update(&speech, &|_| false, report.clone());
    assert!(!fake.said()[0].state().muted);
    s.pause(1, 1, true);
    assert_eq!(s.sounding_changed(), Some((Some(1), None)));
    s.pause(1, 1, false);
    assert_eq!(s.sounding_changed(), Some((None, Some(1))));
    // La siguiente empieza ya callada.
    fake.said()[0].report(Event::End);
    for said in heard.try_iter() {
        s.said(said);
    }
    s.update(&speech, &|_| true, report);
    assert!(fake.said()[1].state().muted);
}

#[test]
fn a_failed_utterance_lets_the_next_one_speak() {
    let (mut s, fake, speech) = bench();
    s.speak(1, 1, 1, 1, say("uno"), true);
    s.speak(2, 2, 1, 1, say("dos"), true);
    let (send, heard) = channel();
    let report = move |said| {
        let _ = send.send(said);
    };
    s.update(&speech, &|_| false, report.clone());
    fake.said()[0].report(Event::Failed(Failure::Synthesis));
    for said in heard.try_iter() {
        s.said(said);
    }
    s.update(&speech, &|_| false, report);
    assert_eq!(marks(&s.take_out()), [(1, "1 SynthesisFailed".into())]);
    assert_eq!(fake.said().len(), 2);
    assert_eq!(fake.said()[1].utterance.text, "dos");
}

/// Unas voces cuya primera lectura muere.
#[derive(Debug, Default)]
struct Broken(std::sync::atomic::AtomicBool);

impl Speech for Broken {
    fn voices(&self) -> Vec<Voice> {
        assert!(self.0.swap(true, std::sync::atomic::Ordering::Relaxed), "la lectura muere");
        super::fake::voices()
    }

    fn speak(&self, _: &Utterance, _: bool, _: sillar_sys_devices::speech::Report) -> Box<dyn Playing> {
        unreachable!("aqui no se habla")
    }
}

/// Lee las voces que pida `s` y devuelve cuantas se le dicen.
fn listed(s: &mut Speaking, speech: &Arc<dyn Speech>) -> usize {
    let (send, heard) = channel();
    s.list(1, 1, 1);
    s.update(speech, &|_| false, move |said| {
        let _ = send.send(said);
    });
    if let Ok(said) = heard.recv_timeout(Duration::from_secs(60)) {
        s.said(said);
    }
    match s.take_out().first() {
        Some((_, _, _, DeviceEvent::Voices { voices })) => voices.len(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_reading_of_the_voices_that_fails_can_be_asked_again() {
    let speech: Arc<dyn Speech> = Arc::new(Broken::default());
    let mut s = Speaking::default();
    assert_eq!(listed(&mut s, &speech), 0);
    assert_eq!(listed(&mut s, &speech), 2);
    // Un hilo que no arranca acaba igual.
    let (send, heard) = channel();
    read_voices(std::thread::Builder::new().stack_size(usize::MAX / 2), speech, move |said| {
        let _ = send.send(said);
    });
    assert!(matches!(heard.try_recv(), Ok(Said::Voices(v)) if v.is_empty()));
}
