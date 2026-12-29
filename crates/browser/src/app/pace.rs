//! El ritmo de las composiciones que piden los lienzos en la GPU. Presentarlos no espera al
//! refresco, asi que sin esto una pagina que presenta en bucle haria componer la ventana sin
//! tope: como mucho una composicion por refresco, y lo que llegue de mas se junta en la
//! siguiente.

use super::Counts;
use crate::chrome::window::BrowserWindow;
use crate::host::vsync::Vsync;
use crate::inbox::Waker;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub struct GlPace {
    /// El hilo que espera al refresco; se crea con el primer lienzo.
    vsync: Option<Vsync>,
    /// Hay una espera pedida.
    asked: bool,
    /// El refresco llego.
    refreshed: Arc<AtomicBool>,
}

impl GlPace {
    /// Un lienzo de la pagina a la vista en `win` presento: se compone ya, o tras el refresco si
    /// en este ya se compuso.
    pub(super) fn present(&mut self, win: &mut BrowserWindow, waker: &Waker, counts: &Counts) {
        if win.gl_composed {
            win.gl_waiting = true;
            return;
        }
        compose(win, counts);
        // Sin hilo del ritmo no habria quien lo quitara: se compone cada vez.
        win.gl_composed = self.ask(waker);
    }

    /// Si el refresco llego, lo que esperaba se compone.
    pub(super) fn tick(&mut self, windows: &mut [BrowserWindow], waker: &Waker, counts: &Counts) {
        if !self.refreshed.swap(false, Ordering::SeqCst) {
            return;
        }
        self.asked = false;
        let mut composed = false;
        for win in windows {
            win.gl_composed = false;
            if std::mem::take(&mut win.gl_waiting) && win.gpu.is_some() {
                compose(win, counts);
                (win.gl_composed, composed) = (true, true);
            }
        }
        if composed {
            self.ask(waker);
        }
    }

    fn ask(&mut self, waker: &Waker) -> bool {
        if self.asked {
            return true;
        }
        let (refreshed, waker) = (self.refreshed.clone(), waker.clone());
        self.asked = self.vsync.get_or_insert_with(Vsync::new).after_refresh(move || {
            refreshed.store(true, Ordering::SeqCst);
            waker();
        });
        self.asked
    }
}

fn compose(win: &mut BrowserWindow, counts: &Counts) {
    win.gpu_video_dirty = true;
    win.win.request_redraw();
    counts.gl_frames.set(counts.gl_frames.get() + 1);
}
