//! El metodo de entrada de las ventanas del navegador: si lo hay, segun quien tiene el teclado.
//!
//! En Windows cada sitio lo dice en el momento ([`hint`]). En los demas sistemas se decide aqui, una
//! vez por suceso, de donde esta el foco y de lo ultimo que dijo la pagina: asi no queda puesto lo
//! de quien ya no tiene el teclado. Con una contrasena, de la pagina o propia, no lo hay. En
//! incognito el campo se marca como sensible y el texto de alrededor no sale de aqui.

use crate::app::App;
use crate::app::window::{BrowserWindow, Focus, px_rect};
use crate::autofill_ui::EditTarget;
use crate::dialogs::Stop;
use sillar_gfx::Rect;
use sillar_protocol::{DialogKind, PageId, SurroundingText};
use sillar_sys::window::{Rect as SRect, Window};

/// Lo ultimo que dijo una pagina del campo con el foco.
pub(crate) struct PageText {
    pub page: PageId,
    pub editable: bool,
    pub password: bool,
    /// Que se escribe: un `content_purpose` de text-input-v3.
    pub purpose: u8,
    /// En pixeles de la pagina.
    pub caret: SRect,
    pub around: Option<SurroundingText>,
    /// Cuantos avisos van antes. Cada uno se vuelve a poner en la ventana aunque diga lo mismo:
    /// tras pedir que se borre, ella da el texto por borrado.
    pub seq: u64,
}

impl PageText {
    pub(crate) fn store(mut self, slot: &mut Option<PageText>) {
        self.seq = slot.as_ref().map_or(0, |t| t.seq.wrapping_add(1));
        *slot = Some(self);
    }
}

/// Lo que hay que decirle a una ventana.
#[derive(Debug, Default, PartialEq)]
pub(crate) enum Ime {
    #[default]
    Off,
    Secret,
    /// Con metodo de entrada: donde esta el cursor si se sabe y, en una pagina, el texto de
    /// alrededor y en que aviso llego, y que se escribe.
    Plain(Option<SRect>, Option<(SurroundingText, u64)>, u8),
}

/// Lo que un sitio sabe en cuanto pasa, para Windows.
pub(crate) fn hint(win: &Window, allowed: bool, area: Option<SRect>) {
    if cfg!(windows) {
        win.set_ime_allowed(allowed);
        if let Some(area) = area {
            win.set_ime_cursor_area(area);
        }
    }
}

impl Ime {
    /// Lo que corresponde a lo dicho por la pagina, que se ve a partir de `(x, y)` en su ventana.
    pub(crate) fn of_page(text: Option<&PageText>, (x, y): (i32, i32)) -> Ime {
        match text {
            Some(t) if t.password => Ime::Secret,
            Some(t) if t.editable => {
                let area = SRect::new(t.caret.x + x, t.caret.y + y, t.caret.width, t.caret.height);
                Ime::Plain(Some(area), t.around.clone().map(|a| (a, t.seq)), t.purpose)
            }
            _ => Ime::Off,
        }
    }

    /// En este orden nunca queda activado, ni un momento, con una contrasena.
    fn apply(&self, win: &Window, incognito: bool) {
        if !matches!(self, Ime::Plain(..)) {
            win.set_ime_allowed(false);
            win.set_ime_surrounding(None);
        }
        win.set_ime_password(*self == Ime::Secret);
        if let Ime::Plain(area, around, purpose) = self {
            if let Some(area) = area {
                win.set_ime_cursor_area(*area);
            }
            win.set_ime_content(*purpose, incognito);
            let around = around.as_ref().filter(|_| !incognito);
            win.set_ime_surrounding(around.map(|(a, _)| (a.text.as_str(), a.cursor as usize, a.anchor as usize)));
            win.set_ime_allowed(true);
        }
    }

    /// Pone `win` como dice `self`, si cambio respecto a lo puesto. `incognito` es el de la ventana.
    pub(crate) fn tell(self, win: &Window, incognito: bool, told: &mut Ime) {
        if *told != self {
            self.apply(win, incognito);
            *told = self;
        }
    }
}

impl BrowserWindow {
    fn ime_wanted(&self) -> Ime {
        let tab = self.tab();
        match self.focus {
            Focus::Omnibox => {
                let o = self.layout.omnibox;
                Ime::Plain(Some(px_rect(Rect::new(o.x + 38.0, o.y + 6.0, 2.0, o.h - 12.0), self.scale)), None, 0)
            }
            Focus::Find => Ime::Plain(None, None, 0),
            // La contrasena de una guardada es el segundo campo de su formulario.
            Focus::PageField if self.page_ui.form_field == 1 && matches!(self.page_ui.editing, Some(EditTarget::Credential(_))) => Ime::Secret,
            Focus::PageField => Ime::Plain(None, None, 0),
            Focus::Dialog => match tab.dialog.as_ref().filter(|d| d.kind == DialogKind::Prompt).map(|d| (d.stop, d.auth.is_some())) {
                Some((Stop::Ok, _)) => Ime::Plain(None, None, 0),
                Some((Stop::Password, true)) => Ime::Secret,
                _ => Ime::Off,
            },
            Focus::Content if self.page_input_allowed() => {
                let (x, y, _, _) = self.layout.content_px;
                Ime::of_page(tab.text_input.as_ref().filter(|t| tab.page == Some(t.page)), (x, y))
            }
            _ => Ime::Off,
        }
    }
}

impl App {
    pub(crate) fn ime_sync(&mut self) {
        if cfg!(windows) {
            return;
        }
        for w in &mut self.windows {
            w.ime_wanted().tell(&w.win, w.incognito, &mut w.ime);
        }
        if let Some(d) = &mut self.doc_pip {
            d.ime_sync();
        }
    }
}
