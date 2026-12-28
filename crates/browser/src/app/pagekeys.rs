//! Los atajos que la pagina ve antes que el navegador, como en Chrome: se le manda la tecla con un
//! numero y, si no la anula, actua el navegador. Mientras contesta, lo que iba a la pagina espera en
//! orden; lo del navegador (sus barras, cerrar, cambiar de pestana o de ventana) pasa en el acto.

use crate::app::App;
use crate::app::cmd::{self, Cmd};
use crate::chrome::window::{BrowserWindow, Focus};
use sillar_protocol::{InputEvent, PageId};
use sillar_sys::window::{EventLoop, KeyEvent, WindowEvent, vk};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Lo que se espera una respuesta antes de actuar sin ella.
const ASK_LIMIT: Duration = Duration::from_secs(1);
/// Sucesos que se retienen como mucho; llenarse es como vencer.
const HELD_MAX: usize = 256;

/// Una pregunta a la pagina de la pestana `tab` sin contestar.
pub(crate) struct Asking {
    tab: u64,
    page: PageId,
    ask: u32,
    key: KeyEvent,
    since: Instant,
    held: VecDeque<WindowEvent>,
    /// La pagina ya hizo por su cuenta lo que pide la tecla.
    done: bool,
}

impl Asking {
    fn new(tab: u64, page: PageId, ask: u32, key: KeyEvent, now: Instant) -> Asking {
        Asking { tab, page, ask, key, since: now, held: VecDeque::new(), done: false }
    }

    fn answered_by(&self, page: PageId, ask: u32) -> bool {
        self.page == page && self.ask == ask
    }

    /// Con un dialogo de la pagina abierto, su proceso espera dentro de el: no esta colgada.
    fn overdue(&self, now: Instant, dialog: bool) -> bool {
        self.held.len() >= HELD_MAX || (!dialog && now.saturating_duration_since(self.since) >= ASK_LIMIT)
    }
}

impl BrowserWindow {
    /// Lo que la tecla haria en el navegador con el foco en la pagina, y que esta ve antes.
    pub(crate) fn page_first(&self, k: &KeyEvent) -> bool {
        if !k.pressed || self.focus != Focus::Content || !self.page_input_allowed() || self.overlay.is_some() {
            return false;
        }
        if let Some(c) = cmd::accelerator(k, true) {
            return match c {
                // Las de edicion ya van detras de su tecla; `Esc` sin carga es de la pagina.
                Cmd::Paste | Cmd::Edit(_) => false,
                Cmd::Stop => self.tab().loading,
                _ => !cmd::reserved(&c, self.layout.fullscreen),
            };
        }
        let m = k.mods;
        let (ctrl, alt) = (m.ctrl && !m.alt, m.alt && !m.ctrl);
        // La barra de direcciones, el menu y la barra de herramientas.
        (ctrl && matches!(k.key, 0x4C | 0x45 | 0x4B))
            || (alt && matches!(k.key, 0x44..=0x46))
            || (matches!(k.key, 0x75 | 0x79) && !m.ctrl && !m.shift)
            || (alt && m.shift && k.key == 0x54)
    }

    /// Si `ev` iba a la pagina y tiene que esperar a que conteste.
    fn holds(&self, ev: &WindowEvent) -> bool {
        // Con el foco en el navegador, o con algo suyo delante, todo pasa.
        if self.focus != Focus::Content || self.overlay.is_some() || self.tab().dialog.is_some() {
            return false;
        }
        let in_page = |x: i32, y: i32| crate::ui::contains(&self.layout.content, x as f32 / self.scale, y as f32 / self.scale);
        match ev {
            WindowEvent::Key(k) => {
                let escapes = k.key == vk::ESCAPE && (self.page_fullscreen.is_some() || self.page_lock.is_some());
                !escapes && !cmd::accelerator(k, true).is_some_and(|c| cmd::reserved(&c, self.layout.fullscreen))
            }
            WindowEvent::Text(_)
            | WindowEvent::ImeStart
            | WindowEvent::ImePreedit { .. }
            | WindowEvent::ImeCommit(_)
            | WindowEvent::ImeEnd
            | WindowEvent::ImeDelete { .. } => true,
            WindowEvent::MouseDown { x, y, .. } | WindowEvent::MouseUp { x, y, .. } => in_page(*x, *y),
            _ => false,
        }
    }
}

impl App {
    /// Manda a la pagina una tecla que el navegador tambien usa, y espera a ver si la anula.
    pub(crate) fn ask_page(&mut self, el: &EventLoop, w: usize, k: KeyEvent) {
        let win = &self.windows[w];
        let Some(page) = win.tab().page else { return };
        let (tab, slow) = (win.tab().id, win.tab().slow_keys);
        self.next_ask = self.next_ask.wrapping_add(1).max(1);
        let ask = self.next_ask;
        let mods = crate::chrome::window::mods(k.mods);
        let event = InputEvent::Key { key: k.key, scancode: crate::chrome::window::scancode(&k), pressed: true, repeat: k.repeat, mods, ask };
        self.exec(el, w, Cmd::PageInput(event));
        // Con la hora de verdad: el reloj de las preguntas se para en las pruebas.
        let asking = Asking::new(tab, page, ask, k, Instant::now());
        self.windows[w].asking = Some(Box::new(asking));
        // Un proceso que no contesto a tiempo no hace esperar otra vez hasta que conteste algo.
        if slow {
            self.settle(el, w, true);
        }
    }

    /// Lo que dice el proceso de `page` de la tecla `ask`.
    pub(crate) fn key_answered(&mut self, el: &EventLoop, w: usize, t: usize, page: PageId, ask: u32, prevented: bool) {
        self.windows[w].tabs[t].slow_keys = false;
        if self.windows[w].asking.as_ref().is_some_and(|a| a.answered_by(page, ask)) {
            self.settle(el, w, !prevented);
        }
    }

    /// La pagina de la pestana `tab` pidio imprimirse: si es lo que se le preguntaba (Ctrl+P), el
    /// navegador no abre otro dialogo.
    pub(crate) fn page_prints(&mut self, w: usize, tab: u64) {
        if let Some(a) = &mut self.windows[w].asking
            && a.tab == tab
            && cmd::accelerator(&a.key, true) == Some(Cmd::Print)
        {
            a.done = true;
        }
    }

    /// Se contesto un dialogo: el plazo de la pregunta que esperaba detras vuelve a empezar.
    pub(crate) fn restart_ask(&mut self, w: usize) {
        if let Some(a) = &mut self.windows[w].asking {
            a.since = Instant::now();
        }
    }

    /// Las preguntas que ya no van a tener respuesta a tiempo se resuelven como sin anular.
    pub(crate) fn expire_asks(&mut self, el: &EventLoop) {
        let now = Instant::now();
        let mut w = 0;
        while w < self.windows.len() {
            let win = &mut self.windows[w];
            if let Some(a) = &win.asking {
                let stuck = win.tabs.iter().find(|t| t.id == a.tab).is_none_or(|t| t.hung || t.page != Some(a.page));
                if stuck || a.overdue(now, win.tab().dialog.is_some()) {
                    if let Some(t) = win.tabs.iter_mut().find(|t| t.id == a.tab) {
                        t.slow_keys = true;
                    }
                    self.settle(el, w, true);
                }
            }
            w += 1;
        }
    }

    /// Retiene `ev` si tiene que esperar a la respuesta. Cambiar de pestana vacia la cola.
    pub(crate) fn hold_for_page(&mut self, el: &EventLoop, w: usize, ev: &WindowEvent) -> bool {
        let win = &self.windows[w];
        let Some(a) = &win.asking else { return false };
        if a.tab != win.tab().id {
            self.windows[w].asking = None;
            return false;
        }
        if !win.holds(ev) {
            return false;
        }
        let now = Instant::now();
        let Some(a) = &mut self.windows[w].asking else { return false };
        a.held.push_back(ev.clone());
        if a.overdue(now, false) {
            self.expire_asks(el);
        }
        true
    }

    /// Cierra la pregunta de la ventana `w`: si no se anulo, actua el navegador; despues se repasa
    /// lo retenido. Si la orden cambio de pestana, solo siguen los atajos: lo demas era para la
    /// pagina de antes.
    fn settle(&mut self, el: &EventLoop, w: usize, unhandled: bool) {
        let Some(a) = self.windows[w].asking.take() else { return };
        if self.windows[w].tab().id != a.tab {
            return;
        }
        let id = self.windows[w].win.id();
        if unhandled && !a.done {
            let mut out = Vec::new();
            self.windows[w].key_unhandled(&self.s, &a.key, &mut out);
            for c in out {
                let Some(w) = self.windows.iter().position(|x| x.win.id() == id) else { return };
                self.exec(el, w, c);
            }
        }
        for ev in a.held {
            let Some(w) = self.windows.iter().position(|x| x.win.id() == id) else { return };
            let win = &self.windows[w];
            if win.tab().id != a.tab && !matches!(&ev, WindowEvent::Key(k) if win.page_first(k)) {
                continue;
            }
            self.window_event(el, w, ev);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_waits_its_limit_and_its_queue_is_bounded() {
        let now = Instant::now();
        let key = KeyEvent { key: 0x46, scancode: 0, extended: false, pressed: true, repeat: false, mods: Default::default() };
        let mut a = Asking::new(1, 2, 3, key, now);
        assert!(a.answered_by(2, 3) && !a.answered_by(2, 4) && !a.answered_by(5, 3));
        assert!(!a.overdue(now + ASK_LIMIT / 2, false) && a.overdue(now + ASK_LIMIT, false));
        // Con un dialogo de la pagina delante no vence.
        assert!(!a.overdue(now + ASK_LIMIT * 10, true));
        a.held.extend(std::iter::repeat_n(WindowEvent::ImeEnd, HELD_MAX));
        assert!(a.overdue(now, true));
    }
}
