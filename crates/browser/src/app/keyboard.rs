//! Quien tiene el teclado: la pagina de la pestana activa o la barra del navegador. Aqui se decide
//! y se le dice al proceso navegador, y aqui se recoge el tabulador que sale de la pagina.

use super::App;
use super::window::{Focus, TOOLBAR_ORDER};
use sillar_protocol::InputEvent;
use sillar_sys::window::{EventLoop, KeyEvent, Modifiers, WindowEvent};

impl App {
    /// Cada pagina de cada ventana sabe si lo que se teclea es para ella. Se llama tras cada
    /// suceso: el navegador solo avisa de lo que cambia.
    pub(crate) fn keyboard_sync(&mut self) {
        for w in &self.windows {
            for (i, t) in w.tabs.iter().enumerate() {
                if let Some(p) = t.page {
                    self.s.procs.set_keyboard(p, i == w.active && w.page_has_keyboard());
                }
            }
        }
    }

    /// El tabulador salio de la pagina de la pestana `t`: hacia delante a la barra de direcciones,
    /// hacia atras al ultimo boton de la barra. Lo tecleado mientras se sabia va ya ahi. A
    /// pantalla completa no hay barra: se da la vuelta.
    pub(crate) fn tab_out(&mut self, el: &EventLoop, w: usize, t: usize, forward: bool, typed: Vec<InputEvent>) {
        let win = &mut self.windows[w];
        if win.active != t || win.focus != Focus::Content {
            return;
        }
        if win.layout.fullscreen {
            if let Some(p) = win.tab().page {
                self.s.procs.tab_into(p, forward);
            }
            return;
        }
        if forward {
            win.focus_omnibox(None);
        } else {
            win.focus = Focus::Toolbar(TOOLBAR_ORDER.len() - 1);
            win.redraw();
        }
        self.keyboard_sync();
        let id = self.windows[w].win.id();
        for event in typed {
            let event = match event {
                InputEvent::Key { key, scancode, pressed, repeat, mods, .. } => {
                    let mods = Modifiers { shift: mods.shift, ctrl: mods.ctrl, alt: mods.alt, win: mods.meta };
                    WindowEvent::Key(KeyEvent { key, scancode, extended: false, pressed, repeat, mods })
                }
                InputEvent::Text { text } => WindowEvent::Text(text),
                _ => continue,
            };
            // Una tecla puede cerrar ventanas: se vuelve a buscar la de origen.
            let Some(w) = self.windows.iter().position(|x| x.win.id() == id) else { return };
            self.window_event(el, w, event);
        }
    }
}
