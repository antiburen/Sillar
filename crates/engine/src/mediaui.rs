//! Controles nativos de `<audio>` y `<video>` (atributo `controls`): disposicion, dibujo,
//! raton y teclado. Los dibuja el motor, no hay arbol de sombra.
//!
//! Teclado con el foco en el elemento: Espacio o Intro reproducen o paran, izquierda y derecha
//! saltan 5 s, arriba y abajo cambian el volumen, Inicio y Fin van a los extremos, M silencia,
//! F alterna la pantalla completa y Escape sale de ella. En un video con subtitulos, C abre su
//! menu; con el abierto, arriba, abajo, Inicio y Fin senalan una fila, Intro o Espacio la eligen y
//! Escape, C o Tab lo cierran. El navegador no tiene aun apoyo a lectores de pantalla.

use crate::controls::{self, label};
use crate::host::{Host, Key};
use crate::media::Media;
use crate::page::Doc;
use crate::paint::{Painter, draw_run};
use sillar_css::ComputedStyle;
use sillar_dom::NodeId;
use sillar_engine_media::Canvas;
pub(crate) use sillar_engine_media::mediaui::{BAR, Part, has_controls, parts};
use sillar_gfx::{Color, Rect};
use sillar_layout::Rect as LRect;

const SEEK_STEP: f64 = 5.0;
const VOLUME_STEP: f64 = 0.05;

/// Los controles y los subtitulos se graban con la pintura de la pagina.
impl Canvas for Painter<'_> {
    fn recorder(&mut self) -> &mut crate::compose::display::Recorder {
        &mut self.rec
    }
    fn scale(&self) -> f32 {
        self.s
    }
    fn snap(&self, r: LRect) -> Rect {
        Painter::snap(self, r)
    }
    fn label(&mut self, st: &ComputedStyle, text: &str, x: f32, baseline: f32, color: Color) {
        label(self, st, text, x, baseline, color);
    }
    fn glyphs(&mut self, run: &sillar_text::ShapedRun, x: f32, baseline: f32, color: Color) {
        draw_run(&mut self.rec, &run.font, run, x, baseline, self.s, color);
    }
}

fn shown(p: &Painter, n: NodeId, m: &Media) -> bool {
    let focused = p.v.ui.focus == Some(n) && p.v.ui.focus_visible;
    sillar_engine_media::mediaui::shown(m, focused)
}

/// Si se ven los controles de `n`, para quien no tiene el elemento prestado.
pub(crate) fn controls_shown(p: &Painter, n: NodeId) -> bool {
    p.v.shared.media.borrow().get(n).is_some_and(|m| shown(p, n, m))
}

/// Dibuja los controles sobre la caja `r` del elemento.
pub(crate) fn paint(p: &mut Painter, n: NodeId, st: &ComputedStyle, r: LRect, full: bool) {
    let v = p.v;
    let media = v.shared.media.borrow();
    let Some(m) = media.get(n) else { return };
    let video = p.doc.element(n).is_some_and(|e| e.is_html("video"));
    if video && !shown(p, n, m) {
        return;
    }
    sillar_engine_media::mediaui::paint(p, m, video, st, r, full);
}

impl Doc {
    /// Caja de contenido en la que se dibujan los controles de `n`.
    fn media_box(&self, n: NodeId) -> Option<LRect> {
        controls::content_box(&self.view, n).map(|c| c.0)
    }

    /// Elemento multimedia con controles y parte que hay en un punto. `hit` es lo que hay ahi
    /// segun el layout.
    pub(crate) fn media_at(&self, hit: Option<NodeId>, x: f32, y: f32) -> Option<(NodeId, Part)> {
        let g = self.view.shared.media.borrow();
        let n = hit?;
        let m = g.get(n)?;
        let doc = self.dom.doc();
        if !has_controls(doc, n, self.view.fullscreen_element() == Some(n), m.controls) {
            return None;
        }
        let video = doc.element(n)?.is_html("video");
        let r = self.media_box(n)?;
        let inside = |b: &LRect| x >= b.x && x < b.right() && y >= b.y && y < b.bottom();
        let found = parts(r, m, video).into_iter().find(|(_, b)| inside(b)).map(|p| p.0);
        found.or((video && inside(&r) && y < r.bottom() - BAR).then_some(Part::Picture)).map(|p| (n, p))
    }

    /// El raton paso por encima: los controles se muestran un rato.
    pub(crate) fn media_hover(&mut self, hit: Option<NodeId>) {
        let now = self.now();
        let woke = {
            let mut g = self.view.shared.media.borrow_mut();
            hit.is_some_and(|n| g.touch(n, Some(now)))
        };
        if woke {
            self.view.canvas.stale = true;
        }
    }

    /// Posicion del raton sobre la barra de progreso o la de volumen.
    pub(crate) fn media_drag(&mut self, n: NodeId, part: Part, x: f32) {
        let Some(r) = self.media_box(n) else { return };
        let base = self.view.shared.base();
        let doc = self.dom.doc();
        let video = doc.element(n).is_some_and(|e| e.is_html("video"));
        let mut g = self.view.shared.media.borrow_mut();
        let Some(b) = g.get(n).and_then(|m| parts(r, m, video).into_iter().find(|p| p.0 == part)).map(|p| p.1) else { return };
        let k = f64::from(((x - b.x) / b.w.max(1.0)).clamp(0.0, 1.0));
        g.user(doc, n, &base, |e, _, clock| match part {
            Part::Track if e.duration.is_finite() => e.seek(e.duration * k, clock),
            Part::Volume => e.set_volume(k, false, true, clock),
            _ => {}
        });
        drop(g);
        self.view.canvas.stale = true;
    }

    /// Clic en una parte de los controles.
    pub(crate) fn media_click(&mut self, host: &mut dyn Host, n: NodeId, part: Part) {
        match part {
            // Con el menu abierto, pulsar la imagen solo lo cierra.
            Part::Picture if self.view.shared.media.borrow().get(n).is_some_and(|m| m.choosing) => self.captions_menu(n, Some(false)),
            Part::Play | Part::Picture => self.media_user(n, |e, _, clock| if e.paused { e.play(None, true, clock) } else { e.pause(clock) }),
            Part::Mute => self.media_user(n, |e, _, clock| {
                // Con el volumen a cero, quitar el silencio no se oiria.
                let v = if e.muted && e.volume == 0.0 { 0.5 } else { e.volume };
                e.set_volume(v, !e.muted, true, clock);
            }),
            Part::Full => self.fullscreen_from_controls(host, n),
            Part::Captions => self.captions_menu(n, None),
            Part::Choice(i) => {
                self.captions_menu(n, Some(false));
                if self.dom.scripted() {
                    self.js(move |w| w.choose_text_track(n, usize::from(i).checked_sub(1)));
                    self.drain(host);
                }
            }
            Part::Track | Part::Volume | Part::Time => {}
        }
    }

    /// Abre o cierra el menu de subtitulos de `n`; sin `open`, lo cambia.
    fn captions_menu(&mut self, n: NodeId, open: Option<bool>) {
        let changed = self.view.shared.media.borrow_mut().choosing(n, open);
        self.view.canvas.stale |= changed;
    }

    /// Un clic fuera de un video cierra su menu de subtitulos.
    pub(crate) fn close_captions_menus(&mut self, except: Option<NodeId>) {
        let changed = self.view.shared.media.borrow_mut().close_menus(except);
        self.view.canvas.stale |= changed;
    }

    /// La fila del menu que senala el teclado y, sin ninguna, la de la pista que se ve.
    fn captions_row(&self, n: NodeId) -> u8 {
        let media = self.view.shared.media.borrow();
        let Some(m) = media.get(n) else { return 0 };
        m.highlight.unwrap_or_else(|| m.choices.iter().position(|c| c.showing).map_or(0, |i| i as u8 + 1))
    }

    /// Mueve la fila senalada entre las que caben en el video.
    fn captions_move(&mut self, n: NodeId, key: Key) {
        let row = self.captions_row(n);
        let Some(r) = self.media_box(n) else { return };
        let mut media = self.view.shared.media.borrow_mut();
        let rows = media.get(n).map_or(0, |m| parts(r, m, true).iter().filter(|p| matches!(p.0, Part::Choice(_))).count());
        let Some(last) = rows.checked_sub(1).map(|l| l as u8) else { return };
        let to = match key {
            Key::Up => row.saturating_sub(1),
            Key::Down => row.saturating_add(1),
            Key::Home => 0,
            _ => last,
        };
        media.highlight(n, to.min(last));
        drop(media);
        self.view.canvas.stale = true;
    }

    /// El boton de pantalla completa (o la tecla F) de un video: entra o sale. Con scripts lo
    /// hace la ventana, como `requestFullscreen`; sin ellos, el motor.
    fn fullscreen_from_controls(&mut self, host: &mut dyn Host, n: NodeId) {
        if self.dom.scripted() {
            self.js(move |w| w.fullscreen_from_controls(n));
            self.drain(host);
        } else if self.view.fullscreen_element() == Some(n) {
            self.view.set_fullscreen(self.dom.doc(), &[]);
            host.fullscreen(0, false);
        } else {
            self.pending_full = Some(n);
            host.fullscreen(1, true);
        }
    }

    pub(crate) fn pointer_lock_reply(&mut self, host: &mut dyn Host, id: u32, result: u8) {
        if self.dom.scripted() {
            self.js(move |w| w.pointer_lock_reply(id, result));
            self.drain(host);
        }
    }

    /// Respuesta del anfitrion a una peticion de pantalla completa o, con `id` cero, la salida
    /// que decidio el.
    pub(crate) fn fullscreen_reply(&mut self, host: &mut dyn Host, id: u32, on: bool) {
        if self.dom.scripted() {
            self.js(move |w| w.fullscreen_reply(id, on));
            self.drain(host);
        } else {
            let pending = self.pending_full.take().filter(|_| id != 0 && on);
            let stack: Vec<NodeId> = pending.into_iter().filter(|&n| self.dom.doc().is_connected(n)).collect();
            self.view.set_fullscreen(self.dom.doc(), &stack);
        }
    }

    /// El elemento del marco `key` entra o sale de pantalla completa porque su documento lo pide.
    pub(crate) fn frame_fullscreen(&mut self, host: &mut dyn Host, key: u32, on: bool) {
        let Some(n) = self.frames.node(key) else { return };
        if self.dom.scripted() {
            self.js(move |w| w.frame_fullscreen(n, on));
            self.drain(host);
        } else {
            let stack: &[NodeId] = if on { &[n] } else { &[] };
            self.view.set_fullscreen(self.dom.doc(), stack);
        }
    }

    pub(crate) fn media_user(&mut self, n: NodeId, f: impl FnOnce(&mut sillar_media::element::Element, &sillar_media::element::Markup, Option<i64>)) {
        let base = self.view.shared.base();
        self.view.shared.media.borrow_mut().user(self.dom.doc(), n, &base, f);
        self.view.canvas.stale = true;
    }

    /// Tecla con el foco en un elemento con controles, o a pantalla completa. `true` si se uso.
    pub(crate) fn media_key(&mut self, host: &mut dyn Host, key: Key, vk: u16) -> bool {
        let full = self.view.fullscreen_element().filter(|n| self.view.shared.media.borrow().get(*n).is_some());
        let Some(n) = full.or(self.view.ui.focus) else { return false };
        if !self.view.shared.media.borrow().get(n).is_some_and(|m| has_controls(self.dom.doc(), n, full == Some(n), m.controls)) {
            return false;
        }
        let jump = |d: f64| {
            move |e: &mut sillar_media::element::Element, _: &sillar_media::element::Markup, clock: Option<i64>| {
                let to = e.current_time(clock) + d;
                e.seek(to.max(0.0), clock);
            }
        };
        let louder = |d: f64| {
            move |e: &mut sillar_media::element::Element, _: &sillar_media::element::Markup, clock: Option<i64>| {
                e.set_volume((e.volume + d).clamp(0.0, 1.0), e.muted && d < 0.0, true, clock);
            }
        };
        let video = self.dom.doc().element(n).is_some_and(|e| e.is_html("video"));
        let (choosing, captions) = self.view.shared.media.borrow().get(n).map_or((false, false), |m| (m.choosing, video && !m.choices.is_empty()));
        match key {
            Key::Escape if choosing => self.captions_menu(n, Some(false)),
            Key::Up | Key::Down | Key::Home | Key::End if choosing => self.captions_move(n, key),
            Key::Space | Key::Enter if choosing => {
                let row = self.captions_row(n);
                self.media_click(host, n, Part::Choice(row));
            }
            // Con el menu abierto no se salta por el video.
            Key::Left | Key::Right if choosing => {}
            Key::Other if vk == u16::from(b'C') && captions => {
                self.captions_menu(n, None);
                if !choosing {
                    let row = self.captions_row(n);
                    self.view.shared.media.borrow_mut().highlight(n, row);
                }
            }
            Key::Space | Key::Enter => self.media_click(host, n, Part::Play),
            Key::Left => self.media_user(n, jump(-SEEK_STEP)),
            Key::Right => self.media_user(n, jump(SEEK_STEP)),
            Key::Up => self.media_user(n, louder(VOLUME_STEP)),
            Key::Down => self.media_user(n, louder(-VOLUME_STEP)),
            Key::Home => self.media_user(n, |e, _, clock| e.seek(0.0, clock)),
            Key::End => self.media_user(n, |e, _, clock| {
                if e.duration.is_finite() {
                    e.seek(e.duration, clock);
                }
            }),
            Key::Other if vk == u16::from(b'M') => self.media_click(host, n, Part::Mute),
            Key::Other if vk == u16::from(b'F') && video => self.media_click(host, n, Part::Full),
            _ => return false,
        }
        let now = self.now();
        self.view.shared.media.borrow_mut().touch(n, Some(now));
        true
    }
}
