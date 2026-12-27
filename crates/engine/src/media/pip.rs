//! La ventana flotante de un video: lo que piden los scripts, lo que contesta el anfitrion y lo
//! que hay que seguir mientras dura (otra fuente, otro tamano, el final).

use crate::host::{Host, PictureInPictureEvent as Event};
use crate::page::Doc;
use sillar_webapi::PipNotice;

impl Doc {
    /// El anfitrion cuenta algo de la ventana flotante del reproductor `player`; `width` y
    /// `height` son los de la ventana.
    pub(crate) fn picture_in_picture(&mut self, host: &mut dyn Host, player: u32, event: Event, width: u32, height: u32) {
        let (asked, shown) = {
            let g = self.view.shared.media.borrow();
            let node = |f: &dyn Fn(&super::Media) -> bool| g.map.iter().find(|(_, m)| f(m)).map(|(n, _)| *n);
            (node(&|m| m.player == Some(player)), node(&|m| m.pip.is_some()))
        };
        let (n, notice) = match event {
            Event::Refused => (asked, PipNotice::Refused),
            Event::Entered => {
                let mut g = self.view.shared.media.borrow_mut();
                let size = asked.and_then(|n| g.size(n)).unwrap_or_default();
                for (&n, m) in g.map.iter_mut() {
                    m.pip = (Some(n) == asked).then_some((player, size));
                }
                (asked, PipNotice::Entered { width, height })
            }
            Event::Resized => (shown, PipNotice::Resized { width, height }),
            Event::Left | Event::Closed => {
                if let Some(n) = shown {
                    if event == Event::Closed {
                        // Cerrar la ventana tambien para el video.
                        self.media_act(host, n, "pause");
                    }
                    if let Some(m) = self.view.shared.media.borrow_mut().map.get_mut(&n) {
                        m.pip = None;
                    }
                }
                (shown, PipNotice::Left)
            }
            Event::Toggle => {
                let playing = shown.and_then(|n| self.view.shared.media.borrow().get(n).map(|m| !m.el.paused));
                if let (Some(n), Some(playing)) = (shown, playing) {
                    self.media_act(host, n, if playing { "pause" } else { "play" });
                }
                return;
            }
        };
        if let Some(n) = n {
            if self.dom.scripted() {
                self.js(move |w| w.picture_in_picture_notice(n, notice));
            } else {
                // Pedida desde el menu: sin scripts solo cambia el estilo.
                let target = match notice {
                    PipNotice::Entered { .. } => Some(n),
                    PipNotice::Left => None,
                    PipNotice::Refused | PipNotice::Resized { .. } => return,
                };
                self.view.set_picture_in_picture(self.dom.doc(), target);
            }
        }
    }
}
