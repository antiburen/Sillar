//! Copiar una contrasena: el portapapeles se vacia a los 30 s si nadie lo cambio entretanto
//! (lo sabe por su contador de cambios), y el texto no entra en el historial de Windows.

use std::io;
use std::time::{Duration, Instant};

/// Plazo tras el que se vacia.
pub const CLEAR_AFTER: Duration = Duration::from_secs(30);

/// Cada cuanto se reintenta un vaciado que aun no se puede.
const RETRY: Duration = Duration::from_secs(1);

/// Operaciones del portapapeles del sistema (sustituibles en las pruebas).
pub trait Clipboard {
    /// Escribe un secreto y devuelve el contador de cambios tras escribirlo.
    fn set_secret(&mut self, text: &str) -> Option<u32>;
    fn sequence(&mut self) -> Option<u32>;
    /// `WouldBlock`: todavia no se puede (en Linux, sin el foco del teclado).
    fn clear(&mut self) -> io::Result<()>;
}

/// El portapapeles de Windows.
pub struct System;

impl Clipboard for System {
    fn set_secret(&mut self, text: &str) -> Option<u32> {
        sillar_sys::window::clipboard::set_secret_text(text).ok()
    }
    fn sequence(&mut self) -> Option<u32> {
        sillar_sys::window::clipboard::sequence_number().ok()
    }
    fn clear(&mut self) -> io::Result<()> {
        sillar_sys::window::clipboard::clear()
    }
}

/// Copia pendiente de vaciar.
#[derive(Default)]
pub struct SecretCopy {
    pending: Option<(u32, Instant)>,
}

impl SecretCopy {
    pub fn copy(&mut self, cb: &mut dyn Clipboard, text: &str, now: Instant) -> bool {
        match cb.set_secret(text) {
            Some(seq) => {
                self.pending = Some((seq, now + CLEAR_AFTER));
                true
            }
            None => false,
        }
    }

    /// Cuando hay que volver a mirar.
    pub fn deadline(&self) -> Option<Instant> {
        self.pending.map(|p| p.1)
    }

    /// Vacia si vencio el plazo y el portapapeles sigue con lo copiado. Devuelve si lo vacio. Si aun no se puede,
    /// sigue pendiente.
    pub fn tick(&mut self, cb: &mut dyn Clipboard, now: Instant) -> bool {
        let Some((seq, at)) = self.pending else { return false };
        if now < at {
            return false;
        }
        self.pending = None;
        if cb.sequence() != Some(seq) {
            return false;
        }
        if cb.clear().is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock) {
            self.pending = Some((seq, now + RETRY));
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        text: Option<String>,
        seq: u32,
        /// Sin el foco.
        blocked: bool,
    }
    impl Clipboard for Fake {
        fn set_secret(&mut self, text: &str) -> Option<u32> {
            self.text = Some(text.into());
            self.seq += 1;
            Some(self.seq)
        }
        fn sequence(&mut self) -> Option<u32> {
            Some(self.seq)
        }
        fn clear(&mut self) -> io::Result<()> {
            if self.blocked {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.text = None;
            self.seq += 1;
            Ok(())
        }
    }

    #[test]
    fn clears_only_if_unchanged() {
        let t0 = Instant::now();
        let (mut cb, mut c) = (Fake::default(), SecretCopy::default());
        assert!(c.copy(&mut cb, "secreta", t0));
        assert!(!c.tick(&mut cb, t0 + Duration::from_secs(29)));
        assert_eq!(cb.text.as_deref(), Some("secreta"));
        assert!(c.tick(&mut cb, t0 + CLEAR_AFTER));
        assert_eq!(cb.text, None);
        // Si el usuario copio otra cosa, no se toca.
        c.copy(&mut cb, "secreta", t0);
        cb.text = Some("suyo".into());
        cb.seq += 1;
        assert!(!c.tick(&mut cb, t0 + CLEAR_AFTER));
        assert_eq!(cb.text.as_deref(), Some("suyo"));
        assert_eq!(c.deadline(), None);
    }

    #[test]
    fn a_clear_that_cannot_be_done_yet_is_tried_again() {
        let t0 = Instant::now();
        let (mut cb, mut c) = (Fake { blocked: true, ..Fake::default() }, SecretCopy::default());
        assert!(c.copy(&mut cb, "secreta", t0));
        assert!(!c.tick(&mut cb, t0 + CLEAR_AFTER));
        assert_eq!((cb.text.as_deref(), c.deadline()), (Some("secreta"), Some(t0 + CLEAR_AFTER + RETRY)));
        cb.blocked = false;
        assert!(c.tick(&mut cb, t0 + CLEAR_AFTER + RETRY));
        assert_eq!((cb.text, c.deadline()), (None, None));
    }
}
