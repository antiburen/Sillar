//! Trabajo encargado a otro hilo que quien lo encargo puede necesitar antes de que llegue: si el hilo
//! aun no lo ha empezado, se lo queda; si va por el, lo espera. Asi nada se hace dos veces.

use std::sync::{Condvar, Mutex, MutexGuard};

enum Stage<T> {
    Queued,
    Running,
    Done(Option<T>),
    Claimed,
}

pub(crate) struct Handoff<T> {
    stage: Mutex<Stage<T>>,
    done: Condvar,
}

impl<T> Default for Handoff<T> {
    fn default() -> Handoff<T> {
        Handoff { stage: Mutex::new(Stage::Queued), done: Condvar::new() }
    }
}

impl<T: Clone> Handoff<T> {
    fn lock(&self) -> MutexGuard<'_, Stage<T>> {
        self.stage.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// En el otro hilo: hace el trabajo, salvo que ya se lo hayan quedado.
    pub fn run(&self, work: impl FnOnce() -> Option<T>) {
        {
            let mut stage = self.lock();
            if !matches!(*stage, Stage::Queued) {
                return;
            }
            *stage = Stage::Running;
        }
        // Si el trabajo entra en panico, quien espera recibe `None` en vez de esperar siempre.
        struct Finish<'a, T: Clone>(&'a Handoff<T>, Option<T>);
        impl<T: Clone> Drop for Finish<'_, T> {
            fn drop(&mut self) {
                *self.0.lock() = Stage::Done(self.1.take());
                self.0.done.notify_all();
            }
        }
        let mut finish = Finish(self, None);
        finish.1 = work();
    }

    /// El resultado, esperandolo si va de camino. `None` si no habia empezado: el trabajo pasa a quien llama.
    pub fn claim(&self) -> Option<Option<T>> {
        let mut stage = self.lock();
        while matches!(*stage, Stage::Running) {
            stage = self.done.wait(stage).unwrap_or_else(|p| p.into_inner());
        }
        if let Stage::Done(result) = &*stage {
            return Some(result.clone());
        }
        *stage = Stage::Claimed;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::mpsc::channel;

    #[test]
    fn claimed_before_it_starts_is_not_done_twice() {
        let h = Handoff::<u32>::default();
        assert_eq!(h.claim(), None);
        h.run(|| panic!("ya no es suyo"));
    }

    #[test]
    fn claim_waits_for_what_is_running() {
        let h = Arc::new(Handoff::<u32>::default());
        let (started, wait) = channel();
        let (release, held) = channel();
        let worker = h.clone();
        let thread = std::thread::spawn(move || {
            worker.run(|| {
                started.send(()).unwrap();
                held.recv().unwrap();
                Some(7)
            });
        });
        wait.recv().unwrap();
        release.send(()).unwrap();
        // Este o no terminado aun el trabajo, `claim` da su resultado.
        assert_eq!(h.claim(), Some(Some(7)));
        assert_eq!(h.claim(), Some(Some(7)));
        thread.join().unwrap();
    }

    #[test]
    fn a_panic_does_not_leave_anyone_waiting() {
        let h = Arc::new(Handoff::<u32>::default());
        let worker = h.clone();
        assert!(std::thread::spawn(move || worker.run(|| panic!("decodificador roto"))).join().is_err());
        assert_eq!(h.claim(), Some(None));
    }
}
