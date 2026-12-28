//! Lo de los cambios de version (`sillar-upgrade`) que toca ventanas: reiniciar para actualizar, la
//! barra de avisos y la sesion que no se restaura sola tras dos arranques que no llegaron.

use super::*;

impl Shared {
    /// Si hay algo que contar en la barra.
    pub(super) fn notice_due(&self) -> bool {
        self.updates.view().notice || self.keeper.notice().is_some() || self.keeper.skips_session()
    }
}

impl App {
    pub(super) fn refresh_notices(&mut self) {
        let due = self.s.notice_due();
        for w in &mut self.windows {
            w.update_notice = due && !w.incognito;
            w.redraw();
        }
    }

    /// Cierra como siempre, preguntando a las paginas, y al salir se pone la nueva. Si se iba a perder
    /// algo, la primera vez solo lo dice, en Configuracion.
    pub(super) fn ask_restart(&mut self, el: &EventLoop, w: usize) {
        let loses = self.windows.iter().any(|x| x.incognito) || self.s.downloads.iter().any(|d| d.cancel.is_some());
        if self.s.keeper.ask_restart(loses) {
            self.exec(el, w, Cmd::Exit);
        } else {
            self.exec(el, w, Cmd::Show(Internal::Settings));
            self.refresh_notices();
        }
    }

    /// Los botones de la barra: restaurar la sesion que no se abrio, o darse por enterado.
    pub(super) fn answer_notice(&mut self, el: &EventLoop, restore: bool) {
        if restore && let Some((session, saved)) = self.skipped.take() {
            for (k, sw) in session.iter().enumerate() {
                self.restore_window(el, sw, k, &saved);
            }
            self.load_restored();
        }
        if self.s.keeper.notice().is_some() || self.s.keeper.skips_session() {
            self.s.keeper.dismiss();
            self.skipped = None;
        } else {
            self.s.updates.dismiss_notice();
        }
        self.refresh_notices();
    }
}
