//! Corte a plazo de lo que un hilo este ejecutando, pedido desde otro.
//!
//! No es del runtime sino del hilo: lo que hay que parar es lo que corra en el, sea de quien sea
//! el runtime, y quien pone el plazo ([`Cutoff::cut_after`]) no lo tiene a mano. Cumplido el
//! plazo, los scripts terminan con el mismo error no capturable que con
//! [`InterruptHandle::interrupt`](crate::InterruptHandle::interrupt), y siguen terminando hasta
//! que se retira ([`Cutoff::disarm`]).

use std::cell::RefCell;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Default)]
struct State {
    at: Option<Instant>,
    /// Este plazo ya corto algo.
    cut: bool,
}

/// Un plazo que se pone desde cualquier hilo al que se somete ([`Cutoff::govern_this_thread`]).
#[derive(Clone, Default)]
pub struct Cutoff(Arc<Mutex<State>>);

thread_local! {
    static GOVERNING: RefCell<Option<Cutoff>> = const { RefCell::new(None) };
}

impl Cutoff {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Los runtimes de este hilo obedecen a este plazo, y a ningun otro.
    pub fn govern_this_thread(&self) {
        GOVERNING.with(|g| *g.borrow_mut() = Some(self.clone()));
    }

    /// Lo que siga corriendo dentro de `after` se corta. Un plazo mas cercano ya puesto se queda.
    pub fn cut_after(&self, after: Duration) {
        let at = Instant::now() + after;
        let mut s = self.state();
        s.at = Some(s.at.map_or(at, |was| was.min(at)));
    }

    /// Retira el plazo; dice si llego a cortar algo.
    pub fn disarm(&self) -> bool {
        std::mem::take(&mut *self.state()).cut
    }
}

/// El plazo del hilo, si tiene uno, se ha cumplido.
pub(crate) fn due() -> bool {
    GOVERNING.with(|g| {
        g.borrow().as_ref().is_some_and(|c| {
            let mut s = c.state();
            let due = s.at.is_some_and(|at| Instant::now() >= at);
            s.cut |= due;
            due
        })
    })
}
