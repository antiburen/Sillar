//! Lo capturado para una transicion entre documentos (css-view-transitions-2), de que el que se va
//! lo deja a que el que llega, en este mismo proceso, lo recoge. La ficha que los une la da el
//! navegador; que sean del mismo origen lo mira el motor del que llega.

use sillar_engine::{Captured, INBOUND_TIMEOUT, MAX_CAPTURE_BYTES};
use std::time::Instant;

/// Capturas esperando a su documento, como mucho. El navegador manda el que llega justo detras, asi
/// que solo se quedan las de una navegacion que no llego a tener pagina. Entre todas, lo que puede
/// ocupar una.
const MAX_CAPTURES: usize = 4;

#[derive(Default)]
pub(super) struct Captures(Vec<(u64, Captured, Instant)>);

impl Captures {
    pub(super) fn put(&mut self, token: u64, captured: Captured, now: Instant) {
        self.expire(now);
        let size = captured.bytes();
        while !self.0.is_empty() && (self.0.len() >= MAX_CAPTURES || self.bytes() + size > MAX_CAPTURE_BYTES) {
            self.0.remove(0);
        }
        self.0.push((token, captured, now + INBOUND_TIMEOUT));
    }

    pub(super) fn take(&mut self, token: u64, now: Instant) -> Option<Captured> {
        self.expire(now);
        let at = self.0.iter().position(|c| c.0 == token)?;
        Some(self.0.remove(at).1)
    }

    pub(super) fn expire(&mut self, now: Instant) {
        self.0.retain(|c| now < c.2);
    }

    /// Cuando caduca la primera.
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.0.iter().map(|c| c.2).min()
    }

    fn bytes(&self) -> usize {
        self.0.iter().map(|c| c.1.bytes()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::{Captured, Captures, MAX_CAPTURES};
    use std::time::{Duration, Instant};

    fn empty() -> Captured {
        Captured { origin: String::new(), viewport: (1.0, 1.0), old: Vec::new() }
    }

    #[test]
    fn a_capture_goes_once_to_its_token_and_does_not_outlive_the_wait() {
        let (mut all, now) = (Captures::default(), Instant::now());
        all.put(7, empty(), now);
        assert!(all.take(8, now).is_none());
        assert!(all.take(7, now).is_some());
        assert!(all.take(7, now).is_none() && all.deadline().is_none());
        all.put(9, empty(), now);
        assert_eq!(all.deadline(), Some(now + Duration::from_secs(4)));
        assert!(all.take(9, now + Duration::from_secs(4)).is_none() && all.deadline().is_none());
        for token in 0..20 {
            all.put(token, empty(), now);
        }
        assert_eq!(all.0.len(), MAX_CAPTURES);
        assert!(all.take(0, now).is_none() && all.take(19, now).is_some());
    }
}
