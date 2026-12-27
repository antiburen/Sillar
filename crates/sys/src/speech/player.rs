//! Lo que suena de una frase ya sintetizada: cuanto se ha oido, que sucesos tocan y que se manda a
//! la salida. Silenciar y pausar se notan al momento porque en la salida hay muy poco en cola y se
//! puede vaciar: lo no oido se vuelve a mandar desde aqui.

use super::Event;
use std::collections::VecDeque;
use std::io;

/// Muestras por segundo, en un canal, de lo que se sintetiza y suena.
pub(super) const RATE: u32 = 22_050;
/// Lo que se deja en cola en la salida como mucho.
const QUEUED: usize = RATE as usize / 10;
/// Lo que se tiene preparado por delante de lo mandado.
const AHEAD: usize = RATE as usize;

/// La salida de sonido: un canal a [`RATE`].
pub(super) trait Output {
    /// Anade al final de la cola; devuelve cuantas muestras cupieron.
    fn write(&mut self, samples: &[f32]) -> io::Result<usize>;
    /// Muestras en cola sin sonar.
    fn queued(&mut self) -> io::Result<usize>;
    fn start(&mut self) -> io::Result<()>;
    fn stop(&mut self) -> io::Result<()>;
    /// Vacia la cola; solo parada.
    fn reset(&mut self) -> io::Result<()>;
}

#[derive(Default)]
pub(super) struct Player {
    /// Lo sintetizado y sin oir, desde la muestra `heard`.
    samples: VecDeque<i16>,
    /// Muestras ya oidas.
    heard: u64,
    /// Muestras ya mandadas a la salida (nunca menos que las oidas).
    written: u64,
    /// Sucesos por avisar, con la muestra en la que tocan.
    marks: VecDeque<(u64, Event)>,
    muted: bool,
    paused: bool,
    started: bool,
}

impl Player {
    pub(super) fn new(muted: bool) -> Player {
        Player { muted, ..Player::default() }
    }

    /// Cuantas muestras mas conviene entregar con [`Player::push`].
    pub(super) fn wanted(&self) -> usize {
        AHEAD.saturating_sub(self.samples.len() - self.sent())
    }

    pub(super) fn push(&mut self, samples: impl IntoIterator<Item = i16>) {
        self.samples.extend(samples);
    }

    /// `event` toca cuando se oiga la muestra `at`.
    pub(super) fn mark(&mut self, at: u64, event: Event) {
        self.marks.push_back((at, event));
    }

    /// Mandadas a la salida y sin oir.
    fn sent(&self) -> usize {
        ((self.written - self.heard) as usize).min(self.samples.len())
    }

    /// Cuenta lo que ha sonado y avisa de los sucesos a los que se ha llegado.
    fn hear(&mut self, out: &mut dyn Output, report: &mut dyn FnMut(Event)) -> io::Result<usize> {
        let queued = out.queued()?;
        let heard = self.written.saturating_sub(queued as u64).max(self.heard);
        let gone = ((heard - self.heard) as usize).min(self.samples.len());
        self.samples.drain(..gone);
        self.heard = heard;
        while self.marks.front().is_some_and(|m| m.0 <= self.heard) {
            if let Some((_, event)) = self.marks.pop_front() {
                report(event);
            }
        }
        Ok(queued)
    }

    /// Avisa de lo oido y, salvo en pausa, repone la cola de la salida.
    pub(super) fn step(&mut self, out: &mut dyn Output, report: &mut dyn FnMut(Event)) -> io::Result<()> {
        if self.paused {
            return Ok(());
        }
        let queued = self.hear(out, report)?;
        let room = QUEUED.saturating_sub(queued).min(self.samples.len() - self.sent());
        if room > 0 {
            let gain = if self.muted { 0.0 } else { 1.0 / 32_768.0 };
            let chunk: Vec<f32> = self.samples.iter().skip(self.sent()).take(room).map(|&s| f32::from(s) * gain).collect();
            self.written += out.write(&chunk)? as u64;
        }
        if !self.started && self.written > self.heard {
            out.start()?;
            self.started = true;
        }
        Ok(())
    }

    /// Se detiene donde esta, con la palabra a medias.
    pub(super) fn pause(&mut self, out: &mut dyn Output, report: &mut dyn FnMut(Event)) -> io::Result<()> {
        if self.paused {
            return Ok(());
        }
        (self.paused, self.started) = (true, false);
        out.stop()?;
        self.hear(out, report).map(|_| ())
    }

    pub(super) fn resume(&mut self) {
        self.paused = false;
    }

    /// Calla o vuelve a oirse sin esperar a lo que habia en cola: se vacia y se manda otra vez
    /// desde lo ultimo oido. La frase sigue avanzando igual.
    pub(super) fn mute(&mut self, muted: bool, out: &mut dyn Output, report: &mut dyn FnMut(Event)) -> io::Result<()> {
        if self.muted == muted {
            return Ok(());
        }
        self.muted = muted;
        out.stop()?;
        self.started = false;
        self.hear(out, report)?;
        out.reset()?;
        self.written = self.heard;
        if !self.paused {
            self.step(out, report)?;
        }
        Ok(())
    }

    /// La salida se ha perdido: lo que tenia en cola se manda a la nueva.
    pub(super) fn lost(&mut self) {
        self.written = self.heard;
        self.started = false;
    }

    /// Si ya ha sonado todo lo entregado.
    pub(super) fn drained(&self) -> bool {
        self.samples.is_empty()
    }

    /// Acabada la frase, avisa de lo que quedara apuntado mas alla de la ultima muestra.
    pub(super) fn finish(&mut self, report: &mut dyn FnMut(Event)) {
        for (_, event) in self.marks.drain(..) {
            report(event);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Una salida que no suena: la prueba dice cuanto se consume.
    #[derive(Default)]
    pub(in crate::speech) struct Speaker {
        pub(in crate::speech) queue: VecDeque<f32>,
        /// Todo lo que ha sonado.
        pub(in crate::speech) played: Vec<f32>,
        pub(in crate::speech) running: bool,
    }

    impl Speaker {
        pub(in crate::speech) fn play(&mut self, samples: usize) {
            if self.running {
                let n = samples.min(self.queue.len());
                self.played.extend(self.queue.drain(..n));
            }
        }
    }

    impl Output for Speaker {
        fn write(&mut self, samples: &[f32]) -> io::Result<usize> {
            self.queue.extend(samples);
            Ok(samples.len())
        }
        fn queued(&mut self) -> io::Result<usize> {
            Ok(self.queue.len())
        }
        fn start(&mut self) -> io::Result<()> {
            self.running = true;
            Ok(())
        }
        fn stop(&mut self) -> io::Result<()> {
            self.running = false;
            Ok(())
        }
        fn reset(&mut self) -> io::Result<()> {
            assert!(!self.running, "solo se vacia parada");
            self.queue.clear();
            Ok(())
        }
    }

    const WORD: Event = Event::Word { index: 4, length: 3 };

    /// Medio segundo de muestras distintas de cero, con una palabra a los 300 ms.
    fn speaking(muted: bool) -> (Player, Speaker, Vec<Event>) {
        let mut player = Player::new(muted);
        player.push((0..RATE / 2).map(|i| 1000 + (i % 1000) as i16));
        player.mark(u64::from(RATE) * 3 / 10, WORD);
        (player, Speaker::default(), Vec::new())
    }

    /// Avanza `ms` de sonido en pasos de 10.
    fn run(player: &mut Player, out: &mut Speaker, told: &mut Vec<Event>, ms: u32) {
        for _ in 0..ms / 10 {
            player.step(out, &mut |e| told.push(e)).unwrap();
            out.play(RATE as usize / 100);
        }
        player.step(out, &mut |e| told.push(e)).unwrap();
    }

    /// Lo que suena en `ms` de [`run`], que avanza de 10 en 10.
    fn samples(ms: u32) -> usize {
        (RATE / 100 * (ms / 10)) as usize
    }

    /// Las muestras de la frase de [`speaking`].
    const ALL: usize = RATE as usize / 2;

    #[test]
    fn an_event_is_told_when_its_audio_has_sounded() {
        let (mut player, mut out, mut told) = speaking(false);
        run(&mut player, &mut out, &mut told, 290);
        assert!(told.is_empty() && !player.drained());
        assert!(out.queue.len() <= QUEUED);
        run(&mut player, &mut out, &mut told, 20);
        assert_eq!(told, [WORD]);
        run(&mut player, &mut out, &mut told, 300);
        assert!(player.drained() && out.queue.is_empty());
        assert_eq!(out.played.len(), ALL);
        assert!(out.played.iter().all(|&s| s != 0.0));
    }

    #[test]
    fn muting_silences_what_was_already_queued() {
        let (mut player, mut out, mut told) = speaking(false);
        run(&mut player, &mut out, &mut told, 100);
        let heard = out.played.len();
        assert!(!out.queue.is_empty());
        player.mute(true, &mut out, &mut |e| told.push(e)).unwrap();
        run(&mut player, &mut out, &mut told, 50);
        // Ni una muestra mas con sonido, y la frase sigue avanzando.
        assert!(out.played[heard..].iter().all(|&s| s == 0.0));
        assert_eq!(out.played.len(), heard + samples(50));
        player.mute(false, &mut out, &mut |e| told.push(e)).unwrap();
        run(&mut player, &mut out, &mut told, 10);
        assert!(out.played[heard + samples(50)..].iter().all(|&s| s != 0.0));
        run(&mut player, &mut out, &mut told, 510);
        assert!(player.drained());
        assert_eq!((out.played.len(), told), (ALL, vec![WORD]));
    }

    #[test]
    fn a_sentence_that_starts_muted_is_heard_when_unmuted() {
        let (mut player, mut out, mut told) = speaking(true);
        run(&mut player, &mut out, &mut told, 310);
        assert!(out.played.iter().all(|&s| s == 0.0));
        assert_eq!(told, [WORD]);
    }

    #[test]
    fn pausing_stops_at_once_and_resumes_where_it_was() {
        let (mut player, mut out, mut told) = speaking(false);
        run(&mut player, &mut out, &mut told, 100);
        let heard = out.played.len();
        player.pause(&mut out, &mut |e| told.push(e)).unwrap();
        run(&mut player, &mut out, &mut told, 1000);
        assert_eq!(out.played.len(), heard);
        assert!(told.is_empty());
        // Silenciar en pausa no la reanuda.
        player.mute(true, &mut out, &mut |e| told.push(e)).unwrap();
        player.mute(false, &mut out, &mut |e| told.push(e)).unwrap();
        run(&mut player, &mut out, &mut told, 100);
        assert_eq!(out.played.len(), heard);
        player.resume();
        run(&mut player, &mut out, &mut told, 500);
        assert_eq!((out.played.len(), told), (ALL, vec![WORD]));
    }

    #[test]
    fn a_new_output_goes_on_from_what_was_heard() {
        let (mut player, mut out, mut told) = speaking(false);
        run(&mut player, &mut out, &mut told, 100);
        let heard = out.played.len();
        let mut other = Speaker::default();
        player.lost();
        run(&mut player, &mut other, &mut told, 500);
        assert_eq!(heard + other.played.len(), ALL);
    }
}
