//! Arrastrar y soltar en la pagina: los sucesos de cada paso (el orden lo pone
//! [`sillar_drag::target`]) y soltar texto en campos y editables. La sesion, con el raton y los
//! demas documentos, es del navegador.

use super::{Drag, Point, Selection, trim, truncate};
use crate::controls;
use crate::forms::{self, Kind};
use crate::hooks::DomEvent;
use crate::host::{Host, Modifiers};
use crate::page::Doc;
use crate::paint::blankframe::frame_point;
use sillar_css::values::UserDrag;
use sillar_dom::NodeId;
use sillar_drag::source::{self, Kind as Dragged};
use sillar_drag::target::{Context, Event, Target, Tree};
use sillar_drag::{Effect, Mods, Offer, Tell, page};
use sillar_webapi::{self as w, FrameStep};
use std::ops::Range;

/// Bytes de texto que se sueltan en un campo o editable.
const MAX_DROPPED: usize = 1 << 20;

/// Un elemento, con los marcos en blanco por los que se llega a el.
#[derive(Clone, PartialEq)]
pub(crate) struct Spot {
    path: Vec<FrameStep>,
    node: NodeId,
}

/// Lo que se quita del origen si el texto se mueve.
pub(crate) enum Movable {
    No,
    Field(Range<usize>),
    Editable(Selection),
}

pub(crate) type Dnd = page::State<Spot, Movable>;

/// Los elementos de la pagina y de sus marcos para el modelo de arrastre.
struct Elements<'a> {
    doc: &'a mut Doc,
    offer: &'a Offer,
}

impl Tree for Elements<'_> {
    type Node = Spot;

    fn fire(&mut self, event: Event, node: &Spot, related: Option<&Spot>, effect: Effect) -> (bool, Effect) {
        let related = related.filter(|r| r.path == node.path).map(|r| r.node);
        let out = self.doc.fire_drag(node, event.name(), self.offer, effect, related);
        (out.cancelled, Effect::from_name(&out.drop))
    }

    fn takes_text(&mut self, spot: &Spot) -> bool {
        let taken = self.doc.at_path(&spot.path, |d, _, _| match d.kind(spot.node) {
            Some(k) if k.is_text() => !forms::disabled(d.dom.doc(), spot.node) && d.dom.doc().attr(spot.node, "readonly").is_none(),
            _ => d.editing_host_of(spot.node).is_some(),
        });
        taken.unwrap_or(false)
    }
}

impl Doc {
    /// El punto esta sobre lo seleccionado del documento.
    pub(crate) fn over_selection(&mut self, x: f32, y: f32) -> bool {
        self.dnd.enabled && self.on_selection(x, y)
    }

    /// Lo mismo, se pueda arrastrar o no.
    pub(crate) fn on_selection(&mut self, x: f32, y: f32) -> bool {
        let Some(s) = self.view.selection.filter(|s| !s.is_empty()) else { return false };
        self.flush();
        let ranges = s.ranges(self.dom.doc());
        ranges.into_iter().any(|(n, r)| self.view.layout.range_rects(n, r).iter().any(|q| q.contains(x, y)))
    }

    /// Al pulsar en `hit` (`selected`: sobre lo seleccionado): `true` si mover el raton lo
    /// arrastraria, y entonces la pulsacion no selecciona.
    pub(crate) fn arm_drag(&mut self, hit: NodeId, selected: bool) -> bool {
        // Lo de un enlace, una imagen o `draggable` pasa aunque nadie lleve el arrastre (ver
        // `drag_moved`); lo seleccionado, solo si alguien lo lleva.
        let css = |n| match self.view.styles.style(n).map(|s| s.misc.user_drag) {
            Some(UserDrag::None) => Some(false),
            Some(UserDrag::Element) => Some(true),
            _ => None,
        };
        let Some((node, kind)) = source::find(self.dom.doc(), hit, selected, &css) else { return false };
        let path = self.frame_path();
        self.dnd.arm(Spot { path, node }, kind);
        true
    }

    /// Se solto sin arrastrar: en lo seleccionado, el cursor va donde se pulso.
    pub(crate) fn disarm_drag(&mut self, x: f32, y: f32) {
        if let Some((spot, Dragged::Selection)) = self.dnd.released() {
            self.caret_at_point(spot.node, x, y);
        }
    }

    pub(crate) fn caret_at_point(&mut self, n: NodeId, x: f32, y: f32) {
        self.flush();
        if self.kind(n).is_some_and(Kind::is_text) {
            let Some((content, st)) = controls::content_box(&self.view, n) else { return };
            let Some(f) = controls::field(&self.view, self.dom.doc(), n, content, &st) else { return };
            let at = f.hit(x, y);
            if let Some(c) = self.view.shared.forms.borrow_mut().get_mut(n) {
                c.edit.move_to(at, false);
            }
            self.show_caret();
        } else if let Some(root) = self.editing_host_of(n) {
            self.focus(Some(root), false);
            self.editable_press(root, Some(n), x, y, 1, Modifiers::default());
        } else {
            let doc = self.dom.doc();
            self.view.selection = self.view.layout.position_at(doc, x, y).map(|p| Selection::caret(Point::text(doc, p.node, p.offset)));
            self.view.canvas.stale = true;
        }
    }

    /// El raton se movio. `true`: empieza un arrastre y el movimiento ya no es de nadie mas.
    pub(crate) fn drag_moved(&mut self, host: &mut dyn Host, left: bool) -> bool {
        // Tras un arrastre que nadie lleva, la pagina no oye nada hasta soltar.
        if self.input.release_taken {
            self.input.release_taken = left;
            if left {
                return true;
            }
        }
        let Some((spot, kind)) = self.dnd.moved(left) else { return false };
        // Como Chrome, la pagina ve primero el movimiento que lo empieza.
        let (x, y) = self.dnd.at;
        self.mouse_moved(host, x, y, left);
        let Some((offer, movable)) = self.at_path(&spot.path, |d, _, _| d.drag_offer(spot.node, kind)).flatten() else { return true };
        let out = self.fire_drag(&spot, "dragstart", &offer, Effect::None, None);
        if out.cancelled {
            return true;
        }
        let allowed = sillar_drag::Allowed::from_name(&out.allowed);
        let offer = Offer { items: out.items, allowed, movable: !matches!(movable, Movable::No) }.bounded();
        // Como Chrome: la pagina deja de ver el puntero, y no habra `mouseup` ni clic.
        self.at_path(&spot.path, |d, _, _| {
            // Lo recibe lo que esta bajo el puntero, no lo arrastrado.
            d.dispatch(d.input.over.unwrap_or(spot.node), DomEvent::Mouse { kind: "pointercancel", x, y, button: 0, clicks: 0 });
            (d.input.pressed, d.input.drag, d.input.held) = (None, Drag::None, None);
            d.view.set_active(d.dom.doc(), None);
        });
        (self.input.pressed, self.input.drag, self.input.held, self.input.left) = (None, Drag::None, None, false);
        if self.dnd.enabled {
            self.dnd.source = Some((spot, movable, offer.clone()));
            host.start_drag(offer);
        } else {
            // Sin quien lo lleve el arrastre acaba en el acto, como uno que se suelta en ningun sitio.
            self.fire_drag(&spot, "dragend", &offer, Effect::None, None);
            self.input.release_taken = true;
        }
        true
    }

    /// Lo que arrastra `n` antes de que la pagina diga nada.
    fn drag_offer(&mut self, n: NodeId, kind: Dragged) -> Option<(Offer, Movable)> {
        let (mut movable, mut text, mut html, mut url, mut image) = (Movable::No, None, None, None, None);
        match kind {
            Dragged::Element => {}
            Dragged::Link | Dragged::Image => {
                let src = |d: &Doc| d.join_in_doc_encoding(&d.base, trim(d.dom.doc().attr(n, "src")?));
                image = (kind == Dragged::Image).then(|| src(self)).flatten();
                url = Some(self.link_of(n).map(|l| l.1).or_else(|| image.clone())?);
            }
            Dragged::Selection if self.kind(n).is_some_and(Kind::is_text) => {
                let forms = self.view.shared.forms.borrow();
                let c = forms.get(n).filter(|c| c.kind != Kind::Password)?;
                (text, movable) = (Some(c.edit.selected().to_string()), Movable::Field(c.edit.selection()));
            }
            Dragged::Selection => {
                let s = self.view.selection?;
                (text, html) = (Some(s.text(self.dom.doc(), &self.view.styles)), self.selected_html());
                // De un elemento con `editContext` no se quita nada: su texto es de la pagina.
                if self.editing_host_of(s.focus.node).is_some_and(|h| !self.dom.doc().has_edit_context(h)) {
                    movable = Movable::Editable(s);
                }
            }
        }
        let items = page::items(kind, url.as_ref().map(|u| u.as_str()), image.as_ref().map(|u| u.as_str()), text, html);
        Some((Offer { items, ..Offer::default() }, movable))
    }

    /// Atiende `f` en el documento del final de `path`, con el punto del raton dentro de el.
    fn at_path<R>(&mut self, path: &[FrameStep], f: impl FnOnce(&mut Doc, f32, f32) -> R) -> Option<R> {
        fn down<R>(d: &mut Doc, path: &[FrameStep], (x, y): (f32, f32), f: impl FnOnce(&mut Doc, f32, f32) -> R) -> Option<R> {
            let Some((step, rest)) = path.split_first() else { return Some(f(d, x, y)) };
            let inside = frame_point(&d.view, step.element, x, y, false)?;
            let mut out = None;
            d.in_frame(*step, |d| out = down(d, rest, inside, f));
            out
        }
        let at = self.dnd.at;
        down(self, path, at, f)
    }

    /// Lo que hay bajo el punto, entrando en los marcos.
    fn spot_under(&mut self, x: f32, y: f32) -> Option<Spot> {
        self.flush();
        let hit = self.view.hit_test(self.dom.doc(), x, y)?;
        if let Some((step, cx, cy)) = self.frame_under(Some(hit), x, y) {
            let mut inner = None;
            self.in_frame(step, |d| inner = d.spot_under(cx, cy));
            if inner.is_some() {
                return inner;
            }
        }
        Some(Spot { path: self.frame_path(), node: hit.element })
    }

    /// Lanza `kind` en `spot`; sin scripts todo queda como esta.
    fn fire_drag(&mut self, spot: &Spot, kind: &'static str, offer: &Offer, effect: Effect, related: Option<NodeId>) -> w::DragOutcome {
        let fired = self.at_path(&spot.path, |d, x, y| {
            if !d.dom.scripted() {
                return None;
            }
            let m = d.input.mods;
            let modifiers = w::Modifiers { ctrl: m.ctrl, shift: m.shift, alt: m.alt, meta: m.meta };
            let (items, allowed, drop) = (offer.items.clone(), offer.allowed.name(), effect.name());
            let event = w::DragEvent { kind, items, allowed, drop, x, y, screen: d.screen_point(), modifiers, related };
            let node = spot.node;
            d.js(move |w| w.drag_event(node, event))
        });
        let unchanged = || w::DragOutcome { cancelled: false, drop: effect.name().into(), allowed: offer.allowed.name().into(), items: offer.items.clone() };
        fired.flatten().unwrap_or_else(unchanged)
    }

    /// Un paso del arrastre. Devuelve el efecto con el que se contesta.
    pub(crate) fn drag_tell(&mut self, tell: Tell) -> Effect {
        let place = |d: &mut Doc, x, y, m: Mods| {
            d.input.at = (x, y);
            d.dnd.at = d.css(x, y);
            d.input.mods = Modifiers { ctrl: m.ctrl, shift: m.shift, alt: m.alt, ..Modifiers::default() };
        };
        let mut target = std::mem::take(&mut self.dnd.target);
        match tell {
            Tell::Step { x, y, mods, source, over, offer } => {
                place(self, x, y, mods);
                if source && let Some((spot, movable, started)) = self.dnd.source.take() {
                    self.fire_drag(&spot, "drag", &started, Effect::None, None);
                    self.dnd.source = Some((spot, movable, started));
                }
                let mut effect = Effect::None;
                if over {
                    let hit = self.spot_under(self.dnd.at.0, self.dnd.at.1);
                    let cx = Context { allowed: offer.allowed, mods, movable: offer.movable, has_text: offer.has_text() };
                    effect = target.over(&mut Elements { doc: self, offer: &offer }, hit.clone(), &cx);
                    if let Some(s) = hit {
                        self.at_path(&s.path, |d, x, y| d.drag_scroll(s.node, x, y));
                    }
                }
                self.dnd.target = target;
                effect
            }
            Tell::Leave => {
                target.leave(&mut Elements { doc: self, offer: &Offer::default() });
                Effect::None
            }
            Tell::Drop { x, y, mods, offer } => {
                place(self, x, y, mods);
                let cx = Context { allowed: offer.allowed, mods, movable: offer.movable, has_text: offer.has_text() };
                let dropped = target.drop(&mut Elements { doc: self, offer: &offer }, &cx);
                if let Some(spot) = dropped.insert {
                    self.drop_text(&spot, &offer, dropped.effect);
                }
                dropped.effect
            }
            Tell::End { x, y, mods, effect } => {
                place(self, x, y, mods);
                (self.input.left, self.dnd.target) = (false, Target::default());
                if let Some((spot, movable, offer)) = self.dnd.source.take() {
                    if effect == Effect::Move {
                        self.at_path(&spot.path, |d, _, _| d.remove_dragged(spot.node, movable));
                    }
                    self.fire_drag(&spot, "dragend", &offer, effect, None);
                }
                Effect::None
            }
        }
    }

    /// Quita del origen el texto que se movio.
    fn remove_dragged(&mut self, n: NodeId, movable: Movable) -> bool {
        match movable {
            Movable::No => false,
            Movable::Field(range) => {
                let held = |d: &Doc| d.view.shared.forms.borrow().get(n).and_then(|c| c.edit.text().get(range.clone()).map(str::to_string));
                let was = held(self);
                // La pagina puede quedarse el texto; y si lo cambio, lo que hay ahi ya es otra cosa.
                if !self.dispatch(n, DomEvent::BeforeInput(String::new(), "deleteByDrag")) || held(self) != was {
                    return false;
                }
                let changed = self.view.shared.forms.borrow_mut().get_mut(n).is_some_and(|c| {
                    c.edit.select(range);
                    c.edit.insert("", None)
                });
                self.after_edit_as(n, changed, DomEvent::Input("deleteByDrag"));
                true
            }
            Movable::Editable(s) => {
                let target = s.ordered(self.dom.doc());
                self.view.selection = Some(s);
                // Su `beforeinput` va con la edicion.
                self.user_edit("deleteByDrag", None, None, Some(target));
                true
            }
        }
    }

    /// Escribe en `spot` el texto soltado. Si se movia desde esta misma pagina, antes se quita.
    fn drop_text(&mut self, spot: &Spot, offer: &Offer, effect: Effect) {
        let part = |kind: &str| offer.items.iter().find(|i| i.0 == kind).map(|i| truncate(&i.1, MAX_DROPPED).to_string());
        let Some(text) = part("text/plain") else { return };
        let html = part("text/html");
        let source = self.dnd.source.as_mut().filter(|s| s.0.path == spot.path && effect == Effect::Move);
        let moved = source.map(|s| (s.0.node, std::mem::replace(&mut s.1, Movable::No)));
        self.at_path(&spot.path, |d, x, y| {
            let field = d.kind(spot.node).is_some_and(Kind::is_text);
            d.caret_at_point(spot.node, x, y);
            match moved {
                Some((from, Movable::Field(r))) if field && from == spot.node => {
                    let at = d.view.shared.forms.borrow().get(from).map(|c| c.edit.caret);
                    let Some(to) = at.and_then(|at| page::without(at, &r)) else { return };
                    if d.remove_dragged(from, Movable::Field(r))
                        && let Some(c) = d.view.shared.forms.borrow_mut().get_mut(from)
                    {
                        c.edit.move_to(to, false);
                    }
                }
                Some((from, Movable::Editable(s))) if !field => {
                    let (a, z) = s.ordered(d.dom.doc());
                    let Some(mut p) = d.view.selection.map(|s| s.focus) else { return };
                    let held = |d: &Doc| (d.dom.doc().text_content(z.node), d.dom.doc().children(z.node).count());
                    let was = held(d);
                    d.remove_dragged(from, Movable::Editable(s));
                    // Si la pagina no dejo quitarlo, el sitio no se mueve.
                    if p.node == z.node && held(d) != was {
                        p.offset = page::offset_without(p.offset, (a.node == z.node).then_some(a.offset), z.offset);
                    }
                    d.view.selection = Some(Selection::caret(p));
                }
                Some((from, movable)) => {
                    d.remove_dragged(from, movable);
                }
                None => {}
            }
            if field {
                d.focus(Some(spot.node), false);
                d.insert_as(spot.node, &text, "insertFromDrop");
            } else {
                // Al quitar lo movido el foco volvio al origen; con `editContext` insertar no lo trae.
                if let Some(h) = d.editing_host_of(spot.node).filter(|&h| d.dom.doc().has_edit_context(h)) {
                    d.focus(Some(h), false);
                }
                d.user_edit("insertFromDrop", Some(text), html, None);
            }
        });
    }

    /// Cerca del borde de algo que se desplaza, se desplaza.
    fn drag_scroll(&mut self, hit: NodeId, x: f32, y: f32) {
        let doc = self.dom.doc();
        let chain: Vec<NodeId> = std::iter::once(hit).chain(doc.ancestors(hit)).chain(doc.document_element()).collect();
        for n in chain {
            let Some(port) = self.view.scroll_box(self.dom.doc(), n) else { continue };
            let (dx, dy) = sillar_drag::edge::velocity((port.x, port.y, port.w, port.h), (x, y));
            if (dx, dy) != (0.0, 0.0) && self.scroller(Some(n), dx, dy).is_some_and(|(by, x, y)| by == n && (x, y) != (0.0, 0.0)) {
                self.scroll_by(Some(n), dx, dy, false);
                return;
            }
        }
    }
}
