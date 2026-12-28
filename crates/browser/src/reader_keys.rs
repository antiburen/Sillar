//! El teclado prestado: cuando el lector pone el foco sobre algo que el no puede hacer, ni se le
//! quita a quien esta escribiendo ni basta una tecla que ya iba a otra cosa para hacerlo.

use std::time::{Duration, Instant};

use crate::app::Shared;
use crate::app::tab::View;
use crate::app::window::*;
use crate::dialogs::Stop;
use sillar_sys::window::{WindowEvent, vk};

/// Lo que tiene que pasar sin teclas para que Intro o Espacio valgan.
const QUIET: Duration = Duration::from_secs(1);
/// A quien ha escrito hace menos no se le quita el foco.
const TYPING: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(crate) struct Lent {
    /// Lo que entra ahora lo manda el lector, no el usuario.
    pub(crate) injecting: bool,
    /// Con el foco puesto por el lector sobre algo negado: desde cuando, o la ultima tecla.
    since: Option<Instant>,
    /// La ultima vez que el usuario escribio.
    typed: Option<Instant>,
}

impl Lent {
    pub(crate) fn mark(&mut self, now: Instant) {
        self.since = Some(now);
    }

    pub(crate) fn clear(&mut self) {
        self.since = None;
    }
}

/// Donde esta el teclado: cambia si el foco se mueve.
#[derive(PartialEq)]
pub(crate) struct KeyboardAt {
    tab: u64,
    focus: Focus,
    page: Option<usize>,
    dialog: Option<(u64, Stop)>,
    menu: Option<usize>,
}

impl BrowserWindow {
    pub(crate) fn keyboard_at(&self) -> KeyboardAt {
        let tab = self.tab();
        let menu = match &self.overlay {
            Some(Overlay::Menu(m)) => m.selected,
            _ => None,
        };
        KeyboardAt { tab: tab.id, focus: self.focus, page: self.page_focus, dialog: tab.dialog.as_ref().map(|d| (d.serial, d.stop)), menu }
    }

    /// Lo que un Intro haria ahora es algo que el lector no puede hacer.
    pub(crate) fn enter_refused(&self, sh: &Shared) -> bool {
        let tab = self.tab();
        let hit = match (&self.overlay, &tab.dialog, self.focus) {
            (Some(Overlay::Menu(m)), ..) => m.selected.map(Hit::MenuItem),
            (_, Some(d), focus) if focus != Focus::Omnibox => (d.stop != Stop::Cancel).then_some(Hit::DialogOk),
            (_, _, Focus::Toolbar(i)) => TOOLBAR_ORDER.get(i).copied(),
            (_, _, Focus::Content) if !matches!(tab.view, View::Web) => self.page_focus.filter(|i| *i < self.page_actions.len()).map(Hit::Page),
            _ => None,
        };
        hit.is_some_and(|h| self.reader_refuses(sh, h))
    }

    /// El lector va a poner el foco sobre algo negado: `false` si el usuario esta escribiendo.
    pub(crate) fn lend_keyboard(&mut self, now: Instant) -> bool {
        let field = !matches!(self.focus, Focus::Toolbar(_) | Focus::Question(_));
        if field && self.lent.typed.is_some_and(|t| now.saturating_duration_since(t) < TYPING) {
            return false;
        }
        self.lent.mark(now);
        true
    }

    /// Un suceso del usuario, antes de atenderlo: `true` si no debe hacer nada.
    pub(crate) fn lent_swallows(&mut self, sh: &Shared, ev: &WindowEvent) -> bool {
        let now = sh.clock.now();
        match ev {
            WindowEvent::MouseDown { .. } => self.lent.clear(),
            WindowEvent::Text(_) | WindowEvent::ImePreedit { .. } | WindowEvent::ImeCommit(_) => {
                self.lent.typed = Some(now);
                self.lent.since = self.lent.since.map(|_| now);
            }
            WindowEvent::Key(k) if k.pressed => {
                if matches!(k.key, vk::BACK | vk::DELETE) || k.mods.ctrl && k.key == 0x56 {
                    self.lent.typed = Some(now);
                }
                let Some(since) = self.lent.since else { return false };
                self.lent.mark(now);
                if matches!(k.key, vk::RETURN | vk::SPACE) && self.enter_refused(sh) {
                    if k.repeat || now.saturating_duration_since(since) < QUIET {
                        return true;
                    }
                    // Una tecla pensada: desde aqui el foco es suyo.
                    self.lent.clear();
                }
            }
            _ => {}
        }
        false
    }

    /// `ev` es una tecla de moverse y hay algo prestado.
    pub(crate) fn lent_walks(&self, ev: &WindowEvent) -> bool {
        let walks = |k: u16| matches!(k, vk::TAB | vk::UP | vk::DOWN | vk::LEFT | vk::RIGHT);
        self.lent.since.is_some() && matches!(ev, WindowEvent::Key(k) if k.pressed && walks(k.key))
    }
}
