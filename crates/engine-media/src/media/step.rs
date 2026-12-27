//! Lo que llega del reproductor y el paso periodico de cada elemento.

use super::{CONTROLS_IDLE, MediaUpdate, Medias, Mem, Order};
use sillar_dom::{Document, NodeId};
use sillar_media::element::{Command, Update};
use sillar_media::shared::{Control, FrameLayout, FrameReader};
use sillar_url::Url;
use std::time::{Duration, Instant};

/// Lo que el motor sabe de un elemento en un paso de [`Medias::tick_node`].
#[derive(Clone, Copy)]
pub struct Look {
    /// Esta a pantalla completa.
    pub full: bool,
    /// Su caja, en px CSS desde la esquina de la ventana.
    pub rect: Option<sillar_layout::Rect>,
    /// Ventana de su documento y la de la pestana (la misma salvo en un marco).
    pub view: (f32, f32),
    pub top: (f32, f32),
    /// El documento se ve.
    pub shown: bool,
    pub now: Instant,
}

/// Distancia a la ventana a la que un video se da por visible.
const MARGIN: f32 = 100.0;
/// Para que un video sin sonido sujete la pantalla: parte suya que se ve y parte de la pestana que
/// ocupa, como en Chrome.
const SEEN_PART: f32 = 0.75;
const SCREEN_PART: f32 = 0.2;

impl Look {
    /// Dentro de la ventana o cerca.
    fn near(&self) -> bool {
        let (vw, vh) = self.view;
        let close = |r: sillar_layout::Rect| r.w > 0.0 && r.h > 0.0 && r.x < vw + MARGIN && r.right() > -MARGIN && r.y < vh + MARGIN && r.bottom() > -MARGIN;
        self.full || self.rect.is_some_and(close)
    }

    /// Lo bastante grande y a la vista para ser lo que se esta mirando.
    fn prominent(&self) -> bool {
        let ((vw, vh), (tw, th)) = (self.view, self.top);
        let big = |r: sillar_layout::Rect| {
            let seen = (r.right().min(vw) - r.x.max(0.0)).max(0.0) * (r.bottom().min(vh) - r.y.max(0.0)).max(0.0);
            seen >= SEEN_PART * r.w * r.h && r.w * r.h > SCREEN_PART * tw * th
        };
        self.full || self.rect.is_some_and(big)
    }
}

impl Medias {
    /// Reparte la novedad `u` del reproductor `player`; `true` si hay que repintar.
    pub fn event(&mut self, doc: &Document, base: &Url, player: u32, u: MediaUpdate) -> bool {
        if self.audio.owns(player) {
            match u {
                MediaUpdate::Control(mem) => self.audio.set_control(player, mem),
                MediaUpdate::AudioRing(mem) => self.audio.set_ring(player, mem),
                _ => {}
            }
            return false;
        }
        let Some(n) = self.map.iter().find(|(_, m)| m.player == Some(player)).map(|(n, _)| *n) else { return false };
        match u {
            MediaUpdate::AudioRing(_) => {}
            MediaUpdate::CaptureRing { ring, control } => {
                if let Some(capture) = self.map.get(&n).and_then(|m| m.capture.as_ref()) {
                    capture.set(ring, control);
                }
            }
            MediaUpdate::Control(mem) => {
                if let Some(m) = self.map.get_mut(&n) {
                    m.control = Some(Control(mem as Mem)).filter(Control::valid);
                }
            }
            MediaUpdate::Frames { memory, width, height } => {
                if let Some(m) = self.map.get_mut(&n) {
                    m.new_frames(FrameLayout::new(width, height).and_then(|l| FrameReader::new(memory, l)));
                }
            }
            MediaUpdate::Origin { opaque } => {
                if let Some(m) = self.map.get_mut(&n) {
                    // Una vez opaca no vuelve a estar limpia con el mismo reproductor.
                    m.clean = Some(!opaque && m.clean.is_none_or(|c| c));
                }
            }
            MediaUpdate::Decoder { gpu } => {
                if let Some(m) = self.map.get_mut(&n) {
                    m.gpu = gpu;
                }
            }
            MediaUpdate::State(mut s) => {
                // La duracion de un `MediaSource` la decide la pagina, no el reproductor.
                if let (Update::Metadata { duration, seekable, .. }, Some(m)) = (&mut s, self.map.get(&n))
                    && m.mse
                {
                    if m.mse_meta {
                        return false;
                    }
                    (*duration, *seekable) = (m.mse_duration, true);
                }
                if doc.get(n).is_some() {
                    self.with(doc, n, base, |e, m, activated, clock| e.update(s, m, activated, clock));
                }
                if let Some(m) = self.map.get_mut(&n) {
                    m.show_new_frames();
                }
            }
        }
        true
    }

    /// El paso de `n`: visibilidad, avisos de tiempo y fotogramas nuevos. Deja en `next`
    /// cuando hace falta el siguiente y en `redraw` si hay que repintar.
    #[allow(clippy::too_many_arguments)]
    pub fn tick_node(
        &mut self,
        doc: &Document,
        n: NodeId,
        base: &Url,
        look: Look,
        next: &mut Option<Instant>,
        redraw: &mut bool,
        request_frame: &mut dyn FnMut(),
    ) {
        let Look { full, shown, now, .. } = look;
        let (near, ambient) = (look.near(), !look.prominent());
        if doc.get(n).is_none() {
            // El nodo ya no existe.
            let m = self.map.remove(&n);
            if let Some((p, _)) = m.as_ref().and_then(|m| m.pip) {
                self.orders.push(Order::Pip(p, crate::host::PictureInPictureAsk::Exit, (0, 0)));
            }
            if let Some(p) = m.and_then(|m| m.player) {
                self.orders.push(Order::Close(p, n));
            }
            return;
        }
        let connected = doc.is_connected(n);
        let Some(m) = self.map.get_mut(&n) else { return };
        m.show_new_frames();
        let listed = doc.attr(n, "controlslist").is_some_and(|l| l.split_ascii_whitespace().any(|t| t == "nofullscreen"));
        *redraw |= std::mem::replace(&mut m.no_fullscreen, listed && !full) != (listed && !full);
        let gone = std::mem::replace(&mut m.connected, connected) && !connected;
        let clock = m.clock();
        // Un `<audio>` no muestra la imagen aunque su archivo la tenga.
        let video = doc.element(n).is_some_and(|e| e.is_html("video"));
        // Quien pide cada fotograma (`requestVideoFrameCallback`) lo usa aunque no se vea.
        let wanted = near || m.frame_wait.is_some();
        // En la ventana flotante se ve aunque la pagina no.
        let floating = m.pip.is_some();
        let watched = floating || (shown && connected && wanted && video);
        if m.el.has_video {
            // Fuera del documento no hay donde verlo, pero la pagina puede estar usandolo.
            let idle = video && !floating && m.el.silent() && (!shown || (connected && !wanted));
            m.el.set_suspended(idle, clock);
            if watched != m.watched && m.player.is_some() {
                m.watched = watched;
                if let Some(p) = m.player {
                    self.orders.push(Order::Command(p, Command::Visible(watched)));
                }
            }
            if let Some(p) = m.player
                && video
                && std::mem::replace(&mut m.ambient, ambient) != ambient
            {
                self.orders.push(Order::Command(p, Command::Ambient(ambient)));
            }
        }
        let Some(m) = self.map.get_mut(&n) else { return };
        // `loop` lo aplica el reproductor: asi un script ocupado no detiene el bucle.
        let looping = doc.element(n).is_some_and(|e| e.attr("loop").is_some());
        if let Some(p) = m.player
            && m.loop_sent != Some((p, looping))
        {
            m.loop_sent = Some((p, looping));
            self.orders.push(Order::Command(p, Command::Loop(looping)));
        }
        let Some(m) = self.map.get_mut(&n) else { return };
        if let Some(t) = m.el.tick(now) {
            *next = Some(next.map_or(t, |x| x.min(t)));
        }
        if shown && watched && m.el.has_video && !m.overlay {
            let seq = m.control.as_ref().map_or(0, Control::frame_seq);
            if seq != 0 && m.gpu && m.seen.map(|s| s.0) != Some(seq) {
                // En la GPU no hay anillo ni nada que convertir: basta repintar una vez para
                // abrir el hueco donde el navegador lo compone (sin esto, un video parado sin
                // `poster` se quedaba sin su primer fotograma).
                m.seen = Some((seq, false));
                *redraw = true;
            }
            *redraw |= seq != 0 && m.frames.is_some() && m.seen.map(|s| s.0) != Some(seq);
            if m.el.advancing() {
                // Al ritmo del monitor: es quien marca cuando se puede mostrar otro.
                request_frame();
            }
        }
        if let Some(base) = m.frame_wait
            && (m.el.advancing() || m.control.as_ref().map_or(0, Control::frame_seq) != base)
        {
            request_frame();
        }
        if shown && near && crate::mediaui::has_controls(doc, n, full, m.controls) {
            // La barra de progreso y la ocultacion de los controles.
            if m.el.advancing() {
                let t = now + Duration::from_millis(250);
                *next = Some(next.map_or(t, |x| x.min(t)));
                *redraw |= !m.el.has_video;
            }
            if let Some(t) = m.touched.map(|t| t + CONTROLS_IDLE) {
                if t <= now {
                    m.touched = None;
                    *redraw = true;
                } else {
                    *next = Some(next.map_or(t, |x| x.min(t)));
                }
            }
        }
        // En la ventana flotante sigue sonando fuera del documento (como en Chrome).
        if gone && !floating {
            self.with(doc, n, base, |e, _, _, clock| e.pause(clock));
        } else {
            self.collect(doc, n);
        }
        self.pip_follow(n, doc.element(n).is_some_and(|e| e.attr("disablepictureinpicture").is_some()));
    }
}
