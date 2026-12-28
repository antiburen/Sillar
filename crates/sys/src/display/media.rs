//! El panel de medios del escritorio (`sillar_desktop::media`): hay uno por programa, de la ventana que lo
//! pide, y solo mientras hay algo que ensenar.

use super::{Shared, Wake};
use crate::window::{PanelButton, PanelState};
use sillar_desktop::media::Media;
use sillar_sys_ffi::linux as libc;
use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::Ordering;

#[derive(Default)]
pub(crate) enum MediaPanel {
    #[default]
    Off,
    /// No se pudo publicar: no se vuelve a probar mientras siga habiendo que ensenar.
    Failed(u32),
    On(u32, Media),
}

impl MediaPanel {
    pub(crate) fn owner(&self) -> Option<u32> {
        match self {
            MediaPanel::Off => None,
            MediaPanel::Failed(window) | MediaPanel::On(window, _) => Some(*window),
        }
    }
}

/// Desde el hilo del panel: hay una orden que recoger.
fn wake(wake: &Wake) {
    if !wake.pending.swap(true, Ordering::AcqRel) {
        let _ = (&wake.write).write_all(&[0]);
    }
}

impl Shared {
    pub(crate) fn set_media(&self, window: u32, state: Option<&PanelState>) -> io::Result<()> {
        let mut panel = self.media.borrow_mut();
        let Some(s) = state else {
            if panel.owner() == Some(window) {
                *panel = MediaPanel::Off;
            }
            return Ok(());
        };
        if matches!(*panel, MediaPanel::Off) {
            let loop_wake = Arc::clone(&self.wake);
            match Media::start(libc::geteuid(), "Sillar", move || wake(&loop_wake)) {
                Ok(media) => *panel = MediaPanel::On(window, media),
                Err(e) => {
                    *panel = MediaPanel::Failed(window);
                    return Err(e);
                }
            }
        }
        match &mut *panel {
            MediaPanel::On(owner, media) => {
                *owner = window;
                let (title, artist, album) = (s.title.clone(), s.artist.clone(), s.album.clone());
                let (playing, next, previous, seek) = (s.playing, s.next, s.previous, s.seek);
                let (duration_ms, position_ms, rate_milli) = (s.duration_ms, s.position_ms, s.rate_milli);
                media.update(sillar_dbus::Track { title, artist, album, playing, next, previous, seek, duration_ms, position_ms, rate_milli });
            }
            MediaPanel::Failed(owner) => *owner = window,
            MediaPanel::Off => {}
        }
        Ok(())
    }

    pub(crate) fn media_buttons(&self, window: u32) -> Vec<PanelButton> {
        use sillar_dbus::Order;
        let button = |order| match order {
            Order::Play => PanelButton::Play,
            Order::Pause => PanelButton::Pause,
            Order::Stop => PanelButton::Stop,
            Order::Next => PanelButton::Next,
            Order::Previous => PanelButton::Previous,
            Order::SeekTo(ms) => PanelButton::SeekTo(ms),
        };
        match &*self.media.borrow() {
            MediaPanel::On(owner, media) if *owner == window => media.take().into_iter().map(button).collect(),
            _ => Vec::new(),
        }
    }
}
