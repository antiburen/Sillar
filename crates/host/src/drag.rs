//! Arrastrar y soltar: la sesion de `sillar_drag` llevada con el raton de la pestana. El renderer
//! solo dice que arrastra, y solo se le cree con la pulsacion que el navegador vio. Los datos
//! viven lo que dura la sesion.

use crate::host::Processes;
use sillar_drag::session::{EVERY, Send, Session};
use sillar_drag::{Allowed, Effect, Mods, Offer};
use sillar_protocol::drag::{DragAsk, DragItem, DragTell};
use sillar_protocol::{DocumentId, InputEvent, Modifiers, MouseButton, PageId, ToRenderer};
use std::sync::Arc;
use std::time::Instant;

/// Un documento de una pagina (la de la pestana o la de un marco).
type Place = (PageId, DocumentId);

const ESCAPE: u16 = 0x1B;

#[derive(Default)]
pub(crate) struct Drags {
    /// El boton izquierdo sigue abajo desde que se pulso en este documento, en este punto de la
    /// pestana. Un arrastre la gasta.
    press: Option<(Place, (i32, i32), Modifiers)>,
    active: Option<Box<Active>>,
}

struct Active {
    session: Session<Place>,
    top: PageId,
    /// Mientras viva, el reloj despierta a quien atiende para que la sesion avance.
    _clock: Arc<()>,
}

fn mods(m: Modifiers) -> Mods {
    Mods { ctrl: m.ctrl, shift: m.shift, alt: m.alt }
}

impl Processes {
    /// Lo que le llega a `page` del usuario: se apunta donde sigue pulsado el boton.
    pub(crate) fn drag_press(&mut self, page: PageId, event: &InputEvent) {
        match *event {
            InputEvent::MouseDown { button: MouseButton::Left, x, y, mods, .. } => {
                let (ox, oy) = self.origin_in_top(page).unwrap_or_default();
                let place = self.pages.get(&page).filter(|p| p.sees_current()).map(|p| (page, p.doc));
                self.drags.press = place.map(|p| (p, (x.saturating_add(ox), y.saturating_add(oy)), mods));
            }
            InputEvent::MouseUp { button: MouseButton::Left, .. } => self.drags.press = None,
            InputEvent::MouseMove { x, y, buttons, mods } => {
                let (ox, oy) = self.origin_in_top(page).unwrap_or_default();
                if let Some(p) = self.drags.press.as_mut() {
                    (p.1, p.2) = ((x.saturating_add(ox), y.saturating_add(oy)), mods);
                }
                if buttons & 1 == 0 {
                    self.drags.press = None;
                }
            }
            _ => {}
        }
    }

    /// Mientras se arrastra, el raton y el teclado de la pestana son de la sesion. `true`: el
    /// evento no es de ninguna pagina.
    pub(crate) fn drag_input(&mut self, top: PageId, event: &InputEvent) -> bool {
        let Some(active) = self.drags.active.as_ref().filter(|a| a.top == top) else { return false };
        let (source, at, held) = (active.session.source, active.session.pos, active.session.mods);
        let (mut pos, mut keys, mut release, mut cancel) = (at, held, false, false);
        let mut over = self.drag_over(top, source, at);
        match *event {
            InputEvent::MouseMove { x, y, buttons, mods: m } => {
                (pos, keys, release) = ((x, y), mods(m), buttons & 1 == 0);
                over = self.drag_over(top, source, pos);
            }
            InputEvent::MouseUp { button: MouseButton::Left, x, y, mods: m } => {
                (pos, keys, release) = ((x, y), mods(m), true);
                over = self.drag_over(top, source, pos);
            }
            InputEvent::MouseLeave {} => over = None,
            InputEvent::MouseDown { button: MouseButton::Right, .. } | InputEvent::Focus { focused: false } => cancel = true,
            InputEvent::Key { key: ESCAPE, pressed: true, .. } => cancel = true,
            InputEvent::Key { mods: m, .. } => keys = mods(m),
            // La rueda sigue desplazando.
            InputEvent::Wheel { .. } | InputEvent::Focus { .. } | InputEvent::SystemMediaKey { .. } => return false,
            _ => {}
        }
        self.drag_step(|session, now, out| {
            if cancel {
                return session.cancel(out);
            }
            session.moved(pos, keys, over, now, out);
            if release {
                session.release(now, out);
            }
        });
        true
    }

    /// El documento de la pestana `top` que hay en `(x, y)`, si admite lo que sale de `source`:
    /// como Chrome, un marco de otro origen no se entera de nada.
    fn drag_over(&self, top: PageId, source: Place, (x, y): (i32, i32)) -> Option<Place> {
        let t = self.pages.get(&top)?;
        if x < 0 || y < 0 || x as u32 >= t.width || y as u32 >= t.height {
            return None;
        }
        let page = self.page_at(top, x, y).0;
        let p = self.pages.get(&page).filter(|p| p.sees_current())?;
        let origin = |page| self.pages.get(&page).and_then(|p| p.ctx.as_ref()).map(|c| &c.origin);
        (page == source.0 || origin(page).is_some_and(|o| Some(o) == origin(source.0))).then_some((page, p.doc))
    }

    pub(crate) fn on_drag(&mut self, page: PageId, doc: DocumentId, ask: DragAsk) {
        match ask {
            DragAsk::Start { items, allowed, movable } => {
                let items = items.into_iter().map(|i| (i.kind, i.data)).collect();
                self.drag_start((page, doc), Offer { items, allowed: Allowed::from_code(allowed), movable }.bounded());
            }
            DragAsk::Answer { seq, effect } => {
                self.drag_step(|session, now, out| session.answered((page, doc), seq, Effect::from_code(effect), now, out));
            }
        }
    }

    /// `from` dice que el usuario empezo a arrastrar.
    fn drag_start(&mut self, from: Place, offer: Offer) {
        let Some(provider) = self.cfg.drag.clone() else { return };
        // Ya hay uno: ni se empieza otro ni se toca.
        if self.drags.active.is_some() {
            return;
        }
        let top = self.top_of(from.0);
        let press = self.drags.press.take_if(|p| p.0 == from).filter(|_| self.pages.get(&top).is_some_and(|t| t.visible));
        let Some((_, pos, keys)) = press.filter(|_| provider.start(&offer)) else {
            // Se solto antes de que llegara, o nunca se pulso: para la pagina, un arrastre sin efecto.
            let tell = DragTell::End { x: 0, y: 0, mods: Modifiers::default(), effect: 0 };
            self.send_page(from.0, ToRenderer::Drag { page: from.0, doc: from.1, tell });
            return;
        };
        let session = Session::new(from, offer, pos, mods(keys), Instant::now());
        let (clock, inbox) = (Arc::new(()), self.inbox.clone());
        let alive = Arc::downgrade(&clock);
        let _ = std::thread::Builder::new().name("sillar-drag".into()).spawn(move || {
            while alive.upgrade().is_some() {
                std::thread::sleep(EVERY);
                inbox.wake();
            }
        });
        let over = self.drag_over(top, from, pos);
        self.drags.active = Some(Box::new(Active { session, top, _clock: clock }));
        // El raton pudo pasar a otro documento antes de que llegara la peticion.
        self.drag_step(|session, now, out| session.moved(pos, mods(keys), over, now, out));
    }

    /// El reloj de la sesion, y lo que la acaba: que se vayan sus documentos o su pestana.
    pub(crate) fn tick_drag(&mut self) {
        let Some(active) = self.drags.active.as_ref() else { return };
        let gone: Vec<Place> = active.session.involved().into_iter().flatten().filter(|p| self.pages.get(&p.0).is_none_or(|s| s.doc != p.1)).collect();
        let hidden = self.pages.get(&active.top).is_none_or(|t| !t.visible);
        self.drag_step(|session, now, out| {
            for place in gone {
                session.gone(place, out);
            }
            if hidden {
                session.cancel(out);
            }
            session.tick(now, out);
        });
    }

    /// Avanza la sesion con `f` y manda lo que pida.
    fn drag_step(&mut self, f: impl FnOnce(&mut Session<Place>, Instant, &mut Vec<Send<Place>>)) {
        let Some(mut active) = self.drags.active.take() else { return };
        let mut out = Vec::new();
        f(&mut active.session, Instant::now(), &mut out);
        for send in out {
            self.drag_send(&active.session, send);
        }
        if !active.session.done() {
            self.drags.active = Some(active);
        }
    }

    fn drag_send(&mut self, session: &Session<Place>, send: Send<Place>) {
        let (Send::Step { to, .. } | Send::Leave { to } | Send::Drop { to, .. } | Send::End { to, .. }) = send;
        if self.pages.get(&to.0).is_none_or(|p| p.doc != to.1) {
            return;
        }
        let (ox, oy) = self.origin_in_top(to.0).unwrap_or_default();
        let (x, y) = (session.pos.0.saturating_sub(ox), session.pos.1.saturating_sub(oy));
        let m = session.mods;
        let mods = Modifiers { ctrl: m.ctrl, shift: m.shift, alt: m.alt, meta: false };
        let (offer, allowed, movable) = (&session.offer, session.offer.allowed.code(), session.offer.movable);
        let items = |offer: &Vec<(String, String)>| offer.iter().map(|(kind, data)| DragItem { kind: kind.clone(), data: data.clone() }).collect();
        let tell = match send {
            // Antes de soltar, solo los tipos.
            Send::Step { seq, source, over, .. } => DragTell::Step { seq, x, y, mods, source, over, allowed, movable, items: items(&offer.kinds()) },
            Send::Leave { .. } => DragTell::Leave {},
            Send::Drop { seq, .. } => DragTell::Drop { seq, x, y, mods, allowed, movable, items: items(&offer.items) },
            Send::End { effect, .. } => DragTell::End { x, y, mods, effect: effect as u8 },
        };
        self.send_page(to.0, ToRenderer::Drag { page: to.0, doc: to.1, tell });
    }
}
