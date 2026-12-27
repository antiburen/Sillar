//! Las preguntas de la barra con el teclado: el foco en sus botones y lo que hacen las teclas ahi.
//! Contestar y cerrar pasan por la misma guarda que el raton (`question_guard`).

use crate::app::Shared;
use crate::app::window::{BrowserWindow, Focus, Hit};
use crate::commands::Cmd;
use sillar_sys::window::{KeyEvent, vk};

impl BrowserWindow {
    /// Los botones de la pregunta de la barra en el orden del tabulador: 0 bloquear, 1 permitir,
    /// 2 permitir esta vez (solo camara y microfono, apilados con ese primero).
    fn question_buttons(&self) -> &'static [u8] {
        match &self.tab().permission {
            Some(p) if p.capture.is_some() => &[1, 2, 0],
            _ => &[0, 1],
        }
    }

    /// Lleva el foco al primer boton de la pregunta de la barra (o al ultimo), si la hay.
    pub(crate) fn focus_question(&mut self, last: bool) -> bool {
        let order = self.question_buttons();
        self.focus_button(if last { order[order.len() - 1] } else { order[0] })
    }

    fn focus_button(&mut self, button: u8) -> bool {
        let tab = self.tab();
        if tab.dialog.is_some() {
            return false;
        }
        let Some(question) = tab.question() else { return false };
        self.blur_omnibox();
        self.question.focused = Some(question);
        self.focus = Focus::Question(button);
        self.redraw();
        true
    }

    /// El foco no salta solo a otra pregunta: si la que lo tenia ya no esta, vuelve a la pagina.
    pub(crate) fn keep_question_focus(&mut self) {
        if matches!(self.focus, Focus::Question(_)) && self.question.focused != self.tab().question() {
            self.focus = Focus::Content;
        }
    }

    /// Una tecla con el foco en el boton `i`; `false` si no es cosa de la pregunta.
    pub(crate) fn question_key(&mut self, s: &Shared, k: &KeyEvent, i: u8, out: &mut Vec<Cmd>) -> bool {
        match k.key {
            vk::TAB => {
                // Entre los botones; fuera de ellos, a la barra de herramientas.
                let order = self.question_buttons();
                let at = order.iter().position(|&b| b == i).unwrap_or(0);
                let next = if k.mods.shift { at.checked_sub(1) } else { Some(at + 1) };
                if let Some(&button) = next.and_then(|n| order.get(n)) {
                    self.focus_button(button);
                } else {
                    self.focus = Focus::Toolbar(if k.mods.shift { 4 } else { 5 });
                    self.redraw();
                }
            }
            vk::RETURN | vk::SPACE => {
                self.question.press_key(s.clock.now(), k.repeat);
                let answer = match (self.tab().permission.is_none(), i) {
                    (false, 0) => Hit::PermBlock,
                    (false, 2) => Hit::PermOnce,
                    (false, _) => Hit::PermAllow,
                    (true, 0) => Hit::DownloadsBlock,
                    (true, _) => Hit::DownloadsAllow,
                };
                self.activate(s, answer, false, out);
            }
            vk::ESCAPE => {
                self.question.press_key(s.clock.now(), k.repeat);
                if self.question.release(self.tab().question()) {
                    out.push(Cmd::QuestionDismiss);
                }
            }
            _ => return false,
        }
        true
    }
}
