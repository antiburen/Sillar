//! Que la pantalla no se apague mientras se ve un video o una pagina lo pide, y que el equipo no se
//! suspenda mientras suena algo. Que hace falta lo dice el anfitrion (`Processes::power_wanted`).
//! En el modo de prueba no se pide nada a Windows: solo se anota (orden `energia`).

use crate::app::App;
use sillar_sys::power::{Keep, PowerRequest};

#[derive(Default)]
pub(crate) struct Power {
    /// Pantalla y equipo, como se pidio la ultima vez.
    pub(crate) wanted: (bool, bool),
    held: [Option<PowerRequest>; 2],
}

impl App {
    pub(crate) fn power_sync(&mut self) {
        let wanted = self.s.procs.power_wanted();
        if std::mem::replace(&mut self.s.power.wanted, wanted) == wanted || self.s.test {
            return;
        }
        // El motivo lo ensena `powercfg /requests`.
        let asked = [(wanted.0, Keep::Display, "Sillar: video or screen wake lock"), (wanted.1, Keep::System, "Sillar: playing audio")];
        for (slot, (on, keep, reason)) in self.s.power.held.iter_mut().zip(asked) {
            if !on {
                *slot = None;
            } else if slot.is_none() {
                // Sin ella la pantalla sigue su ajuste: no hay nada mejor que hacer.
                *slot = PowerRequest::new(keep, reason).ok();
            }
        }
    }
}
