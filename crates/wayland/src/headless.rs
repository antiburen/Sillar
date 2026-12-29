//! Lo que contesta un compositor, dicho por el propio cliente cuando no lo hay ([`Client::headless`]): el
//! tamano y el estado de cada ventana, el foco al ensenarla y el aviso de fotograma, a 60 por segundo.

use crate::Error;
use crate::client::{Client, Event, Platform};
use crate::conn::{Object, Role};
use crate::proto::Kind;
use crate::window::{Pending, State};
use crate::wire::Reader;
use std::time::{Duration, Instant};

/// El monitor inventado, en pixeles.
pub(crate) const SCREEN: (u32, u32) = (1920, 1080);
/// Lo que tarda en \"pintarse\" un fotograma: sin ello, quien anima giraria sin parar.
const FRAME: Duration = Duration::from_micros(16_667);

#[derive(Default)]
pub(crate) struct Offline {
    /// Cuando vencen los fotogramas pendientes.
    due: Option<Instant>,
}

impl<P: Platform> Client<P> {
    /// El `configure` que mandaria el compositor, sin fijar tamano: lo elige la ventana.
    pub(crate) fn offline_configure(&mut self, id: u32, state: State) -> Result<(), Error> {
        let Some(w) = self.windows.get_mut(&id) else { return Ok(()) };
        w.pending = Pending::new(state);
        let object = Object { kind: Kind::XdgSurface, version: 1, role: Role::Window(id), dead: false };
        self.on_xdg_surface(object, &mut Reader::new(&[0; 4]))
    }

    /// Lo entregado se da por ensenado.
    pub(crate) fn offline_present(&mut self, id: u32) -> Result<(), Error> {
        let Some(w) = self.windows.get_mut(&id) else { return Ok(()) };
        let mapped_now = w.shown();
        let toplevel = w.popup.is_none();
        if let Some(offline) = &mut self.offline {
            offline.due.get_or_insert_with(|| Instant::now() + FRAME);
        }
        if !mapped_now {
            return Ok(());
        }
        for popup in self.popups_of(id) {
            self.realize(popup)?;
        }
        // Como un compositor: el teclado, para la ventana recien ensenada.
        if toplevel && self.input.keyboard != Some(id) {
            self.keyboard_gone();
            self.input.keyboard = Some(id);
            self.events.push_back(Event::Focus { window: id, focused: true });
        }
        Ok(())
    }

    /// Una ventana que se oculta pierde el teclado.
    pub(crate) fn offline_unfocus(&mut self, id: u32) {
        if self.input.keyboard == Some(id) {
            self.keyboard_gone();
        }
    }

    pub(crate) fn offline_frame_due(&self) -> Option<Instant> {
        self.offline.as_ref()?.due
    }

    pub(crate) fn offline_frames(&mut self, now: Instant) {
        if self.offline_frame_due().is_none_or(|due| due > now) {
            return;
        }
        if let Some(offline) = &mut self.offline {
            offline.due = None;
        }
        let waiting: Vec<(u32, u32)> = self.windows.iter().filter_map(|(&id, w)| Some((id, w.frame?))).collect();
        for (id, frame) in waiting {
            self.on_frame(id, frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attributes, Contents, Rect, Selection};
    use std::fs::File;
    use std::io;

    /// Sin compositor no se pide nada al sistema.
    struct Nothing;

    impl Platform for Nothing {
        type Fd = ();
        type Pool = ();
        type Pipe = File;

        fn pipe(&mut self) -> io::Result<(File, ())> {
            unreachable!()
        }
        fn writer(&mut self, (): ()) -> io::Result<File> {
            unreachable!()
        }
        fn create_pool(&mut self, _: usize) -> io::Result<((), ())> {
            unreachable!()
        }
        fn write_pool(&mut self, (): &(), _: usize, _: &[u8]) -> io::Result<()> {
            unreachable!()
        }
        fn read_file(&mut self, (): (), _: usize) -> io::Result<Vec<u8>> {
            unreachable!()
        }
        fn cursor(&mut self, _: &[&str], _: u32) -> Option<crate::CursorImage> {
            unreachable!()
        }
    }

    /// Un navegador que lleva dias sin pantalla abre y cierra ventanas sin parar: nada se acumula.
    #[test]
    fn a_client_without_compositor_sends_nothing_and_keeps_nothing() {
        let mut client = Client::headless(Nothing);
        let attrs = Attributes { title: "t", app_id: "a", size: (40, 30), min_size: (0, 0), visible: true };
        let mut after_first = 0;
        for round in 0..3000 {
            let window = client.create_window(&attrs).unwrap();
            let canvas = client.take_canvas(window, 40, 30).unwrap();
            client.commit_canvas(window, canvas, 40, 30, None).unwrap();
            let popup = client.create_popup(window, Rect::new(1, 1, 8, 8), false).unwrap();
            client.set_visible(popup, true).unwrap();
            client.copy(Selection::Clipboard, Contents { text: Some("x"), ..Default::default() }).unwrap();
            client.set_title(window, "otro").unwrap();
            client.destroy_window(popup).unwrap();
            client.destroy_window(window).unwrap();
            while client.poll_event().is_some() {}
            assert!(client.output().0.is_empty() && client.output().1.is_empty());
            if round == 0 {
                after_first = client.object_count();
            }
            assert_eq!(client.object_count(), after_first, "ronda {round}");
        }
    }

    #[test]
    fn a_redraw_waits_for_the_frame_and_the_frame_for_its_time() {
        let mut client = Client::headless(Nothing);
        let attrs = Attributes { title: "t", app_id: "a", size: (4, 4), min_size: (0, 0), visible: true };
        let window = client.create_window(&attrs).unwrap();
        let canvas = client.take_canvas(window, 4, 4).unwrap();
        client.commit_canvas(window, canvas, 4, 4, None).unwrap();
        while client.poll_event().is_some() {}
        client.request_redraw(window);
        let due = client.transfer_deadline().unwrap();
        client.pump(due - Duration::from_nanos(1)).unwrap();
        assert_eq!(client.poll_event(), None);
        client.pump(due).unwrap();
        assert_eq!(client.poll_event(), Some(Event::Redraw { window }));
        assert_eq!(client.transfer_deadline(), None);
    }
}
