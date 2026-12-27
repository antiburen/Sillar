//! Lo que un control despliega sobre la pagina: la lista de un `<select>`, las sugerencias de
//! un `<input list>`, el calendario, las listas de hora y el selector de color. Que hay, donde va y que hacen las
//! teclas lo dice sillar-editing ([`sillar_editing::listbox`], [`sillar_editing::picker`]); aqui se pinta
//! y se atiende. La pagina no ve nada de lo que pasa dentro: solo `input` y `change` en su campo.

use crate::controls::{label, line, measure, paint_bar, paint_bar_in};
use crate::hooks::DomEvent;
use crate::host::{Key, Modifiers};
use crate::page::Doc;
use crate::paint::Painter;
use crate::view::View;
use sillar_css::values::Visibility;
use sillar_dom::{Document, NodeId};
use sillar_editing::forms::{self, Kind};
use sillar_editing::listbox::{Content, List, Popup};
use sillar_editing::picker::color::Palette;
use sillar_editing::picker::{Act, Body, End, Look, Model, Move, Op, Open, Outcome, Press, Shown, draw, font};
use sillar_editing::suggest;
use sillar_gfx::{BorderSide, BorderStyle, Color, Gradient, Paint, Point, Radii};
use sillar_layout::Rect;
use std::rc::Rc;

/// El campo sigue en la pagina, activo y a la vista, y el puntero libre.
fn usable(v: &View, doc: &Document, n: NodeId) -> bool {
    let fixed = !doc.is_connected(n) || forms::disabled(doc, n) || doc.attr(n, "readonly").is_some() || v.ui.pointer_lock.is_some();
    !fixed && v.styles.style(n).is_some_and(|s| s.inherited.visibility == Visibility::Visible)
}

/// El campo puede ofrecer sugerencias: de texto, con el foco y utilizable.
fn suggests(v: &View, doc: &Document, n: NodeId) -> bool {
    v.ui.focus == Some(n) && v.shared.forms.borrow().kind(n) == Some(Kind::Text) && usable(v, doc, n)
}

/// El campo del selector `open` sigue pudiendo tenerlo: utilizable, con el foco donde estaba y
/// sin haber cambiado de tipo.
fn holds(v: &View, doc: &Document, n: NodeId, open: &Open) -> bool {
    let kind = v.shared.forms.borrow().kind(n);
    let same = match &open.body {
        Body::Moment(ty, _) => kind == Some(Kind::Moment(*ty)),
        Body::Color(_) => kind == Some(Kind::Color),
    };
    same && usable(v, doc, n) && v.ui.focus == open.focus
}

/// El campo de fecha u hora `n` tal como esta, para su selector.
fn model(v: &View, doc: &Document, n: NodeId, open: &Open) -> Option<Model> {
    let Body::Moment(ty, _) = open.body else { return None };
    Model::of(&v.shared.forms.borrow(), doc, n, ty, v.utc_offset_ms)
}

/// Lo que se ve de `popup`; `None` si ya no puede verse.
fn shown(v: &View, doc: &Document, popup: &Popup) -> Option<Shown> {
    let n = popup.node;
    let field = v.layout.bounding_client_rect(n)?;
    match &popup.content {
        Content::Picker(open) => {
            if !holds(v, doc, n, open) {
                return None;
            }
            match &open.body {
                Body::Moment(_, state) => {
                    let model = model(v, doc, n, open)?;
                    Some(model.show(model.place(field, v.env.css_size())?, state))
                }
                Body::Color(palette) => palette.show(field, v.env.css_size()),
            }
        }
        Content::List(list) => {
            if list.suggest.is_some() && !suggests(v, doc, n) {
                return None;
            }
            let st = v.styles.style(n)?;
            let shaper = v.shared.shaper();
            let forms = v.shared.forms.borrow();
            let (width, height) = v.env.css_size();
            list.show(doc, n, field, (width, height, line(&shaper, &st).0 + 4.0), &forms, &|t| measure(&shaper, &st, t))
        }
    }
}

/// Donde esta lo desplegado, en px CSS.
pub(crate) fn rect(v: &View, doc: &Document, popup: &Popup) -> Option<Rect> {
    shown(v, doc, popup).map(|s| s.rect)
}

pub(crate) fn paint(p: &mut Painter, popup: &Popup) {
    let (v, doc) = (p.v, p.doc);
    let Some(shown) = shown(v, doc, popup) else { return };
    let own = v.styles.style(popup.node);
    let dark = own.as_ref().is_some_and(|s| s.inherited.color_scheme.use_dark(v.env.dark));
    let (look, st, hover, palette) = match &popup.content {
        Content::Picker(open) => {
            let palette = if let Body::Color(p) = &open.body { Some(p) } else { None };
            (if dark { Look::Dark } else { Look::Light }, Rc::new(font()), open.hover, palette)
        }
        Content::List(_) => {
            let Some(st) = own else { return };
            (if dark { Look::DarkList } else { Look::List }, st, None, None)
        }
    };
    let color = |(r, g, b)| Color::rgb(r, g, b);
    let shaper = v.shared.shaper();
    let q = p.snap(shown.rect);
    p.rec.shadow(q, Radii::uniform(look.radius() * p.s), Point::new(0.0, 2.0 * p.s), 8.0 * p.s, 0.0, Color::rgba(0, 0, 0, 70), false);
    let depth = p.rec.depth();
    p.rec.push_clip(q, Radii::default());
    let ops = match palette {
        Some(palette) => palette.draw(shown.rect, look),
        None => draw(&shown, look, hover, line(&shaper, &st), &|t| measure(&shaper, &st, t)),
    };
    for op in ops {
        match op {
            Op::Fill(at, radius, c) => p.rec.rounded_rect(p.snap(at), Radii::uniform(radius * p.s), color(c)),
            Op::Line(at, radius, width, c) => {
                let side = BorderSide { width: p.line(width), color: color(c), style: BorderStyle::Solid };
                p.rec.border(p.snap(at), Radii::uniform(radius * p.s), [side; 4]);
            }
            Op::Text(x, baseline, text, c) => {
                label(p, &st, &text, x, baseline, color(c));
            }
            Op::Shade(at, stops, down) => {
                let at = p.snap(at);
                let end = if down { Point::new(at.x, at.bottom()) } else { Point::new(at.right(), at.y) };
                let stops = stops.into_iter().map(|(o, (r, g, b), a)| (o, Color::rgba(r, g, b, a))).collect();
                p.rec.rect(at, Paint::Gradient(std::sync::Arc::new(Gradient::linear(Point::new(at.x, at.y), end, stops))));
            }
        }
    }
    p.rec.pop_to(depth);
    if let Some([visible, total, at]) = shown.bar {
        let track = Rect::new(shown.rect.right() - 11.0, shown.rect.y + 1.0, 10.0, shown.rect.h - 2.0);
        match look {
            Look::DarkList => paint_bar_in(p, track, true, (visible, total, at), (Color::rgb(66, 66, 66), Color::rgb(104, 104, 104))),
            _ => paint_bar(p, track, true, visible, total, at),
        }
    }
}

/// Lo que una tecla dice a un desplegable.
fn pressed(key: Key, shift: bool) -> Option<Press> {
    Some(match key {
        Key::Escape => Press::Escape,
        Key::Enter => Press::Enter,
        Key::Space => Press::Space,
        Key::Tab => Press::Tab { back: shift },
        Key::Left => Press::Move(Move::Left),
        Key::Right => Press::Move(Move::Right),
        Key::Up => Press::Move(Move::Up),
        Key::Down => Press::Move(Move::Down),
        Key::PageUp => Press::Move(Move::PageUp),
        Key::PageDown => Press::Move(Move::PageDown),
        Key::Home => Press::Move(Move::Home),
        Key::End => Press::Move(Move::End),
        _ => return None,
    })
}

impl Doc {
    /// Abre el selector del campo de fecha, hora o color `n`, si puede tenerlo y cabe.
    pub(crate) fn open_picker(&mut self, n: NodeId) {
        // Ya abierto en ese campo (una pagina llama a `showPicker()` al pulsarlo): sigue como esta.
        if self.view.popup.as_ref().is_some_and(|p| p.node == n && p.picker()) {
            return;
        }
        self.flush();
        let value = self.view.shared.forms.borrow().text(n).unwrap_or_default();
        let body = match self.kind(n) {
            Some(Kind::Moment(ty)) => Body::Moment(ty, Default::default()),
            Some(Kind::Color) => Body::Color(Box::new(Palette::new(self.dom.doc(), n, &value))),
            // `showPicker()` en un campo con sugerencias las abre.
            Some(Kind::Text) => {
                self.suggest(n);
                return;
            }
            _ => return self.open_list(n),
        };
        let popup = Popup { node: n, content: Content::Picker(Open::new(body, self.view.ui.focus, value)) };
        if shown(&self.view, self.dom.doc(), &popup).is_some() {
            self.view.popup = Some(popup);
            self.view.canvas.stale = true;
        }
    }

    /// Despliega la lista del `<select>` `n`, si es de una fila.
    pub(crate) fn open_list(&mut self, n: NodeId) {
        if self.kind(n) != Some(Kind::Select) || forms::rows(self.dom.doc(), n) != 1 {
            return;
        }
        let list = List::open(&self.view.shared.forms.borrow(), self.dom.doc(), n);
        self.view.popup = Some(Popup { node: n, content: Content::List(list) });
        self.view.canvas.stale = true;
    }

    /// Ofrece en el campo `n` las sugerencias de su `<datalist>` para lo escrito. `false` si no
    /// hay ninguna, y entonces cierra las que tuviera.
    pub(crate) fn suggest(&mut self, n: NodeId) -> bool {
        if self.kind(n) != Some(Kind::Text) || suggest::datalist(self.dom.doc(), n).is_none() {
            return false;
        }
        self.flush();
        let doc = self.dom.doc();
        let list = suggests(&self.view, doc, n).then(|| List::suggestions(doc, n, &self.view.shared.forms.borrow().text(n)?)).flatten();
        let any = list.is_some();
        if any || self.view.popup.as_ref().is_some_and(|p| p.node == n && !p.modal()) {
            self.view.popup = list.map(|l| Popup { node: n, content: Content::List(l) });
            self.view.canvas.stale = true;
        }
        any
    }

    pub(crate) fn picker_open(&self) -> bool {
        self.view.popup.as_ref().is_some_and(Popup::picker)
    }

    /// Algo desplegado que se queda con el raton y el teclado: el selector o la lista de un
    /// `<select>`.
    pub(crate) fn popup_modal(&self) -> bool {
        self.view.popup.as_ref().is_some_and(Popup::modal)
    }

    /// La lista de un `<select>` esta abierta.
    pub(crate) fn list_open(&self) -> bool {
        self.view.popup.as_ref().and_then(Popup::list).is_some_and(|l| l.suggest.is_none())
    }

    /// El punto cae sobre lo desplegado.
    pub(crate) fn popup_covers(&self, x: f32, y: f32) -> bool {
        self.view.popup.as_ref().and_then(|p| rect(&self.view, self.dom.doc(), p)).is_some_and(|r| r.contains(x, y))
    }

    /// El selector abierto; el de fecha u hora, con lo que hay ahora en su campo.
    fn picker(&mut self) -> Option<(NodeId, Option<Model>, &mut Open)> {
        let Popup { node: n, content: Content::Picker(open) } = self.view.popup.as_ref()? else { return None };
        let (n, doc) = (*n, self.dom.doc());
        let model = model(&self.view, doc, n, open);
        if !holds(&self.view, doc, n, open) || matches!(open.body, Body::Moment(..)) && model.is_none() {
            return None;
        }
        match &mut self.view.popup.as_mut()?.content {
            Content::Picker(open) => Some((n, model, open)),
            Content::List(_) => None,
        }
    }

    /// Pone al dia lo desplegado, o lo cierra si su campo ya no puede tenerlo. La lista de un
    /// `<select>` se queda como esta.
    pub(crate) fn sync_popup(&mut self) {
        let Some(n) = self.view.popup.as_ref().filter(|p| !matches!(&p.content, Content::List(l) if l.suggest.is_none())).map(|p| p.node) else {
            return;
        };
        self.flush();
        let (doc, text) = (self.dom.doc(), self.view.shared.forms.borrow().text(n).unwrap_or_default());
        let found = match self.view.popup.as_mut().map(|p| &mut p.content) {
            Some(Content::List(list)) => list.refresh(doc, n, &text),
            // Un script pudo cambiar el color.
            Some(Content::Picker(Open { body: Body::Color(palette), .. })) => {
                palette.sync(&text);
                true
            }
            _ => true,
        };
        if !found || self.view.popup.as_ref().is_some_and(|p| shown(&self.view, doc, p).is_none()) {
            self.view.popup = None;
            self.view.canvas.stale = true;
        }
    }

    /// Cierra lo desplegado. Con `commit`, el selector avisa con `change` de lo elegido.
    pub(crate) fn close_popup(&mut self, commit: bool) {
        let Some(popup) = self.view.popup.take() else { return };
        self.view.canvas.stale = true;
        let Content::Picker(open) = popup.content else { return };
        // A un campo que ya no esta en el documento no se le avisa.
        if commit && self.dom.doc().is_connected(popup.node) && self.view.shared.forms.borrow().text(popup.node).is_some_and(|v| v != open.changed) {
            self.dispatch(popup.node, DomEvent::Simple("change"));
        }
    }

    /// Elige la fila `i` de la lista abierta y la cierra.
    fn choose_row(&mut self, i: usize) {
        let Some(Popup { node: n, content: Content::List(list) }) = self.view.popup.take() else { return };
        self.view.canvas.stale = true;
        if list.suggest.is_none() {
            self.choose(n, vec![i]);
            // Como Chrome, elegir en la lista desplegada acaba con un `click` en el `<select>`, cambie o no.
            self.dispatch(n, DomEvent::Mouse { kind: "click", x: 0.0, y: 0.0, button: 0, clicks: 0 });
            return;
        }
        let doc = self.dom.doc();
        let Some(option) = list.option(doc, n, i) else { return };
        let changed = suggest::accept(&mut self.view.shared.forms.borrow_mut(), doc, n, option);
        self.after_edit_as(n, changed, DomEvent::Input("insertReplacementText"));
        // Escribir lo elegido la habria vuelto a abrir.
        self.close_popup(false);
        if changed {
            self.dispatch(n, DomEvent::Simple("change"));
        }
    }

    /// Pone en el campo lo elegido y avisa con `input`.
    fn picker_set(&mut self, n: NodeId, value: &str) {
        if self.view.shared.forms.borrow_mut().pick(self.dom.doc(), n, value) {
            self.after_edit_as(n, true, DomEvent::Simple("input"));
        }
    }

    /// Hace en el campo `n` lo que pide el selector tras una tecla, un clic o la rueda.
    fn picker_apply(&mut self, n: NodeId, out: Outcome) {
        self.view.canvas.stale = true;
        if let Some(value) = out.set {
            self.picker_set(n, &value);
        }
        // Lo que se hizo al oir `input` puede haberlo cerrado ya.
        let original = match self.view.popup.as_mut().filter(|p| p.node == n).map(|p| &mut p.content) {
            Some(Content::Picker(open)) if out.end == Some(End::Restore) => open.restore(),
            Some(Content::Picker(_)) if out.end == Some(End::Commit) => return self.close_popup(true),
            _ => return,
        };
        self.picker_set(n, &original);
        self.close_popup(false);
    }

    /// Una tecla con algo desplegado; `false` si ademas sigue a la pagina.
    pub(crate) fn popup_key(&mut self, key: Key, mods: Modifiers) -> bool {
        if self.picker_open() {
            self.picker_key(key, mods);
            return true;
        }
        let Some(popup) = &self.view.popup else { return false };
        let (n, doc, modal) = (popup.node, self.dom.doc(), popup.modal());
        // En un `<select>` las letras buscan ([`Doc::type_text`]) y los modificadores no cuentan.
        if modal && key == Key::Other {
            return true;
        }
        let rows = shown(&self.view, doc, popup).map_or(1, |s| s.items.len());
        let press = pressed(key, mods.shift).filter(|_| modal || !(mods.ctrl || mods.alt || mods.meta));
        let Some(Content::List(list)) = self.view.popup.as_mut().map(|p| &mut p.content) else { return false };
        let step = list.press(doc, n, press, rows);
        self.view.canvas.stale = true;
        if let Some(i) = step.choose {
            self.choose_row(i);
        } else if step.close {
            self.view.popup = None;
        }
        !step.pass
    }

    /// Una tecla con el selector abierto: ninguna llega a la pagina ni mueve su foco.
    fn picker_key(&mut self, key: Key, mods: Modifiers) {
        let Some((n, model, open)) = self.picker() else { return self.close_popup(false) };
        if mods.ctrl || mods.alt || mods.meta {
            return;
        }
        let Some(press) = pressed(key, mods.shift) else { return };
        let out = match (&mut open.body, model) {
            (Body::Moment(_, state), Some(model)) => model.press(state, press),
            (Body::Color(palette), _) => palette.press(press),
            _ => return,
        };
        self.picker_apply(n, out);
    }

    /// Un boton del raton con algo desplegado; `false` si ademas sigue a la pagina.
    pub(crate) fn popup_press(&mut self, x: f32, y: f32, left: bool) -> bool {
        if let Some(Content::Picker(open)) = self.view.popup.as_mut().map(|p| &mut p.content) {
            open.release();
        }
        let Some(popup) = &self.view.popup else { return false };
        let shown = shown(&self.view, self.dom.doc(), popup);
        let act = shown.as_ref().filter(|_| left).and_then(|s| s.at(x, y)).map(|(_, a)| a);
        let rect = shown.as_ref().map(|s| s.rect);
        let inside = rect.is_some_and(|r| r.contains(x, y));
        // Un clic fuera de unas sugerencias las cierra y ademas es de la pagina.
        let kept = inside || popup.modal();
        // Fuera de la lista de un `<select>` se queda lo elegido con el teclado.
        let keyed = popup.list().filter(|l| l.suggest.is_none()).and_then(|l| l.keyed);
        if !inside {
            match keyed {
                Some(i) => self.choose_row(i),
                None => self.close_popup(true),
            }
        } else if let Some(Act::Row(i)) = act {
            self.choose_row(i);
        } else if let Some(act) = act
            && let Some(rect) = rect
            && let Some((n, model, open)) = self.picker()
        {
            let out = match (&mut open.body, model, act) {
                (Body::Moment(_, state), Some(model), _) => model.act(state, act),
                (Body::Color(palette), _, Act::Color(zone)) => palette.press_at(zone, rect, x, y),
                _ => return kept,
            };
            self.picker_apply(n, out);
        }
        kept
    }

    /// La rueda con algo desplegado; `false` si sigue a la pagina.
    pub(crate) fn popup_wheel(&mut self, x: f32, y: f32, notches: f32) -> bool {
        let Some(popup) = &self.view.popup else { return false };
        let (n, doc, modal) = (popup.node, self.dom.doc(), popup.modal());
        let shown = shown(&self.view, doc, popup);
        let rows = shown.as_ref().map_or(1, |s| s.items.len());
        let inside = shown.filter(|s| s.rect.contains(x, y));
        let column = inside.as_ref().map(|s| s.column(x));
        match self.view.popup.as_mut().map(|p| &mut p.content) {
            Some(Content::List(list)) if list.suggest.is_none() || inside.is_some() => {
                if notches != 0.0 {
                    list.wheel(doc, n, notches < 0.0, rows);
                    self.view.canvas.stale = true;
                }
            }
            // Sobre la rejilla pasa de pagina y sobre una columna la mueve. Fuera no hace nada.
            Some(Content::Picker(_)) => {
                let Some(column) = column else { return true };
                self.view.canvas.stale = true;
                let Some((n, Some(model), Open { body: Body::Moment(_, state), .. })) = self.picker() else { return true };
                if let Some(down) = state.notch(notches) {
                    let out = model.wheel(state, column, down);
                    self.picker_apply(n, out);
                }
            }
            _ => {
                self.close_popup(false);
                return modal;
            }
        }
        true
    }

    /// El raton se movio sobre lo desplegado: `false` si no esta sobre ello.
    pub(crate) fn popup_hover(&mut self, x: f32, y: f32) -> bool {
        let shown = self.view.popup.as_ref().and_then(|p| shown(&self.view, self.dom.doc(), p));
        // Arrastrando en el selector de color se sigue aunque se salga de el.
        let (held, rect) = (self.input.left, shown.as_ref().map(|s| s.rect));
        if let Some(rect) = rect
            && let Some((n, _, Open { body: Body::Color(palette), .. })) = self.picker()
        {
            if held && palette.drag.is_some() {
                let out = palette.drag_to(rect, x, y);
                self.picker_apply(n, out);
                return true;
            }
            palette.drag = None;
        }
        let Some(shown) = shown.filter(|s| s.rect.contains(x, y)) else { return false };
        let at = shown.at(x, y);
        let moved = match self.view.popup.as_mut().map(|p| &mut p.content) {
            Some(Content::Picker(open)) => std::mem::replace(&mut open.hover, at.map(|a| a.0)) != open.hover,
            Some(Content::List(list)) => matches!(at, Some((_, Act::Row(i))) if list.point_at(i)),
            None => false,
        };
        self.view.canvas.stale |= moved;
        true
    }

    /// Lo que hacen Espacio y Alt+Abajo en un campo de fecha u hora. `false` si no es el caso.
    pub(crate) fn picker_shortcut(&mut self, key: Key, mods: Modifiers) -> bool {
        let plain = !mods.ctrl && !mods.meta && !mods.shift;
        if !(plain && (key == Key::Space && !mods.alt || key == Key::Down && mods.alt)) {
            return false;
        }
        let Some(n) = self.view.ui.focus.filter(|n| matches!(self.kind(*n), Some(Kind::Moment(_)))) else { return false };
        self.open_picker(n);
        self.picker_open()
    }

    /// Los campos sobre cuyo icono se pulsa en `x`.
    pub(crate) fn on_picker_icon(&self, n: NodeId, x: f32) -> bool {
        crate::controls::content_box(&self.view, n).is_some_and(|(content, st)| x >= content.right() - (2.2 * st.font.font_size.0).round())
    }
}
