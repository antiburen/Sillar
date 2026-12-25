//! El reloj de un elemento con un `MediaStream` en `srcObject`.

use std::time::{Duration, Instant};

/// El tiempo que lleva en marcha.
#[derive(Default)]
pub struct Live {
    before: Duration,
    since: Option<Instant>,
}

impl Live {
    pub fn run(&mut self, on: bool) {
        match (on, self.since) {
            (true, None) => self.since = Some(Instant::now()),
            (false, Some(since)) => {
                self.before += since.elapsed();
                self.since = None;
            }
            _ => {}
        }
    }

    /// Como el de un reproductor, en unidades de 100 ns.
    pub fn clock(&self) -> i64 {
        let total = self.before + self.since.map_or(Duration::ZERO, |s| s.elapsed());
        i64::try_from(total.as_nanos() / 100).unwrap_or(i64::MAX)
    }
}
