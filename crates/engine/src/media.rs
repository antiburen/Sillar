//! `<audio>` y `<video>` de un documento.
//!
//! Cada elemento tiene su maquina de estados ([`rsm_media::element`]), que comparten los
//! scripts, los controles nativos y el reproductor. El reproductor es del anfitrion: aqui se
//! le dan ordenes y se lee su memoria compartida (reloj y fotogramas).
//!
//! Un fotograma nuevo solo se convierte a BGRA cuando se va a pintar, y a mitad de resolucion
//! si el hueco es pequeno. Los buferes se reutilizan.
//!
//! Un video que nadie ve (pestana oculta o fuera de la ventana) y que no suena se para de
//! verdad: ni reloj, ni descarga, ni decodificacion. Si suena, solo deja de decodificar imagen.
//!
//! El estado y el reproductor estan en `rsm-engine-media`; aqui, lo que necesita el documento.

use crate::host::Host;
use crate::page::Doc;
use rsm_dom::NodeId;
pub use rsm_engine_media::MediaUpdate;
pub(crate) use rsm_engine_media::media::{Look, Media, Medias, Order, is_media, lazy, playable};
use rsm_media::element::{Command, Update};
use rsm_webapi as w;
use std::time::Instant;

mod extra;
mod live;
mod menu;
mod panel;
mod pip;

/// Distancia a la ventana a la que un video se da por visible.
const MARGIN: f32 = 100.0;

impl Doc {
    /// Novedad del reproductor `player`.
    pub(crate) fn media_event(&mut self, player: u32, u: MediaUpdate) {
        let base = self.view.shared.base();
        let doc = self.dom.doc();
        if self.view.shared.media.borrow_mut().event(doc, &base, player, u) {
            self.view.canvas.stale = true;
        }
    }

    /// Paso periodico: visibilidad, avisos de tiempo y fotogramas nuevos. Devuelve cuando hace
    /// falta el siguiente.
    pub(crate) fn media_tick(&mut self, host: &mut dyn Host, now: Instant) -> Option<Instant> {
        if self.view.shared.media.borrow().is_empty() {
            return None;
        }
        let base = self.view.shared.base();
        let nodes: Vec<NodeId> = self.view.shared.media.borrow().map.keys().copied().collect();
        let (vw, vh) = self.view.env.css_size();
        let shown = self.view.env.visible;
        let mut next: Option<Instant> = None;
        let mut redraw = false;
        for n in nodes {
            let doc = self.dom.doc();
            let full = self.view.fullscreen_element() == Some(n);
            let near = full
                || self
                    .view
                    .layout
                    .bounding_client_rect(n)
                    .is_some_and(|r| r.w > 0.0 && r.h > 0.0 && r.x < vw + MARGIN && r.right() > -MARGIN && r.y < vh + MARGIN && r.bottom() > -MARGIN);
            let look = Look { full, near, shown, now };
            self.view.shared.media.borrow_mut().tick_node(doc, n, &base, look, &mut next, &mut redraw, &mut || host.request_frame());
        }
        if redraw {
            self.view.canvas.stale = true;
        }
        self.live_ended();
        let cue = self.text_tracks(now);
        next.into_iter().chain(cue).min()
    }

    /// Los medios con `loading="lazy"` que ya estan cerca de lo visible empiezan a cargar; en un
    /// documento sin scripts ninguno espera.
    pub(crate) fn reveal_lazy_media(&mut self, host: &mut dyn Host) {
        let scripted = self.dom.scripted();
        let near: Vec<NodeId> = {
            let g = self.view.shared.media.borrow();
            g.map.iter().filter(|(n, m)| m.el.held() && (!scripted || self.view.near_viewport(**n))).map(|(n, _)| *n).collect()
        };
        if near.is_empty() {
            return;
        }
        let base = self.view.shared.base();
        for n in near {
            self.view.shared.media.borrow_mut().reveal(self.dom.doc(), n, &base);
        }
        self.media_flush(host);
    }

    /// Entrega las ordenes al anfitrion y los avisos a los scripts. `true` si hubo avisos.
    pub(crate) fn media_flush(&mut self, host: &mut dyn Host) -> bool {
        // Los scripts de esta vuelta ya acabaron: es el "estado estable" de la seleccion de recurso.
        let doc = self.dom.doc();
        let eager = |n: NodeId| !lazy(doc, n);
        let waiting: Vec<NodeId> =
            self.view.shared.media.borrow().map.iter().filter(|(n, m)| m.el.awaits_stable() || m.el.held() && eager(**n)).map(|(n, _)| *n).collect();
        if !waiting.is_empty() {
            let base = self.view.shared.base();
            let doc = self.dom.doc();
            let mut g = self.view.shared.media.borrow_mut();
            for n in waiting {
                g.with(doc, n, &base, |e, m, _, _| e.stable(m));
            }
        }
        let (orders, notices, resized, audio, pip, captures, silenced) = {
            let mut g = self.view.shared.media.borrow_mut();
            // Antes de llevarse las ordenes: las aperturas de estos reproductores salen en esta vuelta.
            let (captures, silenced) = (g.pending_captures(), g.silenced_captures());
            let pip = std::mem::take(&mut g.pip_notices);
            (
                std::mem::take(&mut g.orders),
                std::mem::take(&mut g.notices),
                std::mem::take(&mut g.resized),
                std::mem::take(&mut g.audio.orders),
                pip,
                captures,
                silenced,
            )
        };
        for o in audio {
            use rsm_engine_media::webaudio::AudioOrder as A;
            match o {
                A::Open { player, rate } => host.audio_open(player, rate),
                A::Play(p, on) => host.media_command(p, if on { Command::Play } else { Command::Pause { at: None } }),
                A::Close(p) => host.media_close(p),
            }
        }
        for o in orders {
            match o {
                Order::Open { player, node, .. } if self.is_live(node) => self.live_open(player, node),
                Order::Open { player, node, object: Some(object), .. } => {
                    // El `MediaSource` de un worker: no es una direccion que la CSP juzgue.
                    if self.dom.scripted() && self.js(|w| w.media_object_attach(object, node)).unwrap_or(false) {
                        if let Some(m) = self.view.shared.media.borrow_mut().map.get_mut(&node) {
                            m.mse = true;
                        }
                        host.media_open_mse(player);
                    } else {
                        let error = Update::Error { code: 4, message: "The MediaSourceHandle cannot be attached.".into() };
                        self.media_event(player, MediaUpdate::State(error));
                    }
                }
                Order::Open { player, node, url, cors, mime, object: None } => {
                    // `media-src`, tambien de un `MediaSource`: lo negado falla como una fuente
                    // que no se puede usar.
                    let Some(lists) = self.media_csp(host, &url) else {
                        let error = Update::Error { code: 4, message: "Content Security Policy (media-src)".into() };
                        self.media_event(player, MediaUpdate::State(error));
                        continue;
                    };
                    // Una URL `blob:` puede ser de un `MediaSource` de la pagina: no hay red.
                    let mse = url.starts_with("blob:") && self.dom.scripted() && self.js(|w| w.media_source_attach(&url, node)).unwrap_or(false);
                    if mse {
                        if let Some(m) = self.view.shared.media.borrow_mut().map.get_mut(&node) {
                            m.mse = true;
                        }
                        host.media_open_mse(player);
                    } else {
                        let audio = self.dom.doc().element(node).is_some_and(|e| e.is_html("audio"));
                        let blob = self.dom.script().and_then(|s| s.window.media_blob(&url));
                        host.media_open_csp(player, &url, cors, &mime, lists, blob, audio);
                    }
                }
                Order::Command(p, c) => match self.live_node(p) {
                    Some(node) => self.live_command(node, c),
                    None => host.media_command(p, c),
                },
                Order::Close(p, node) => {
                    host.media_close(p);
                    if self.dom.scripted() {
                        self.js(|w| w.media_source_detach(node));
                        self.js(|w| w.media_stream(node, w::StreamPlayback::Close));
                    }
                }
                Order::Release(p) => host.media_close(p),
                Order::Mse(p, r) => host.media_source(p, r),
                Order::Pip(p, ask, (width, height)) => host.picture_in_picture(p, ask, width, height),
            }
        }
        for p in captures {
            host.media_command(p, Command::Capture);
        }
        for url in silenced {
            host.warn(&format!("MediaElementAudioSource outputs zeroes due to CORS access restrictions for {url}"), &url);
        }
        for n in resized {
            let doc = self.dom.doc();
            if doc.is_connected(n) {
                self.view.content_resized(doc, n);
            }
        }
        // Pistas de texto cambiadas desde un script: el siguiente paso las repasa.
        let tracks = self.view.shared.media.borrow().map.values().any(|m| m.tracks_dirty);
        if !self.dom.scripted() {
            // Sin scripts solo queda el estilo de lo que salio de la ventana flotante.
            if pip.iter().any(|(_, x)| matches!(x, w::PipNotice::Left)) {
                self.view.set_picture_in_picture(self.dom.doc(), None);
            }
            return false;
        }
        if notices.is_empty() && pip.is_empty() {
            self.media_hold();
            return tracks;
        }
        for (n, x) in notices {
            if self.dom.doc().get(n).is_some() {
                self.js(move |w| w.media_notice(n, x));
            }
        }
        for (n, x) in pip {
            if self.dom.doc().get(n).is_some() {
                self.js(move |w| w.picture_in_picture_notice(n, x));
            }
        }
        self.media_hold();
        true
    }

    /// Dice a la pagina que elementos no puede recoger todavia; los demas los suelta.
    fn media_hold(&mut self) {
        let doc = self.dom.doc();
        let busy: Vec<NodeId> = {
            let g = self.view.shared.media.borrow();
            if g.map.is_empty() {
                return;
            }
            let busy = |m: &Media| m.pip.is_some() || m.el.has_pending_activity(m.mse);
            g.map.iter().filter(|(n, m)| is_media(doc, **n) && busy(m)).map(|(n, _)| *n).collect()
        };
        self.js(move |w| w.hold_media(&busy));
    }

    /// Pausa todo lo que suena o se reproduce.
    pub(crate) fn media_pause(&mut self) {
        let base = self.view.shared.base();
        let nodes: Vec<NodeId> = self.view.shared.media.borrow().map.iter().filter(|(_, m)| !m.el.paused).map(|(n, _)| *n).collect();
        for n in nodes {
            self.view.shared.media.borrow_mut().action(self.dom.doc(), n, &base, w::MediaAction::Pause);
        }
    }

    /// Cierra todos los reproductores (el documento se va).
    pub(crate) fn media_close(&mut self, host: &mut dyn Host) {
        let mut g = self.view.shared.media.borrow_mut();
        for p in g.map.drain().filter_map(|(_, m)| m.player) {
            host.media_close(p);
        }
        for p in g.audio.close_all() {
            host.media_close(p);
        }
        g.orders.clear();
        g.notices.clear();
        g.pip_notices.clear();
    }
}
