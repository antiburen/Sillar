//! La barra de avisos: que no se saben los ajustes (no se pueden leer ni ellos ni su copia) y lo que
//! se apaga mientras, con el boton para volver a intentarlo; o, la primera vez, que se buscan
//! actualizaciones y como apagarlo. No toma el foco ni tapa la pagina.

use crate::app::Shared;
use crate::app::window::{BrowserWindow, Hit};
use crate::strings as s;
use crate::ui::{Align, Painter, theme::Theme};
use sillar_gfx::Rect;

pub(crate) const HEIGHT: f32 = 36.0;

impl BrowserWindow {
    pub(crate) fn paint_notice(&self, p: &mut Painter<'_, Hit>, sh: &Shared, t: &Theme, r: Rect) {
        p.rect(r, t.toolbar);
        p.rect(Rect::new(r.x, r.bottom() - 1.0, r.w, 1.0), t.separator);
        let button = Rect::new(r.right() - 132.0, r.y + 4.0, 120.0, r.h - 8.0);
        let mut text_end = button.x - 12.0;
        let text = if self.settings_notice {
            self.button(p, t, button, s::settings_retry(), Hit::RetrySettings, false);
            s::settings_unread_notice()
        } else if let Some(told) = sh.keeper.notice() {
            self.button(p, t, button, s::UPDATE_NOTICE_OK, Hit::UpdateNoticeOk, false);
            told
        } else if sh.keeper.skips_session() {
            self.button(p, t, button, s::UPDATE_NOTICE_OK, Hit::UpdateNoticeOk, false);
            let restore = Rect::new(button.x - 128.0, button.y, 120.0, button.h);
            self.button(p, t, restore, s::SESSION_RESTORE, Hit::RestoreSession, true);
            text_end = restore.x - 12.0;
            s::SESSION_SKIPPED.get()
        } else {
            sh.updates.notice_painted();
            self.button(p, t, button, s::UPDATE_NOTICE_OK, Hit::UpdateNoticeOk, false);
            let settings = Rect::new(button.x - 128.0, button.y, 120.0, button.h);
            self.button(p, t, settings, s::SETTINGS, Hit::UpdateNoticeSettings, false);
            text_end = settings.x - 12.0;
            s::UPDATE_NOTICE.get()
        };
        let (x, w) = (r.x + 12.0, text_end - r.x - 12.0);
        // En una ventana estrecha, en dos lineas: no se corta como se apaga.
        if self.settings_notice || sh.ui.measure(text, 13.0, false) <= w {
            p.text_in(text, Rect::new(x, r.y, w, r.h), 13.0, t.text, false, Align::Left);
        } else {
            p.paragraph(text, x, r.y + 2.0, w, 13.0, t.text, 16.0);
        }
    }
}
