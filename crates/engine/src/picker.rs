//! El calendario desplegable y las listas de hora de los campos de fecha y hora: donde van, como
//! se pintan y que hacen el teclado y el raton. Lo que hay en ellos es de
//! [`rsm_editing::picker`]. Como la lista de un `<select>`, lo dibuja el motor encima de la
//! pagina, que no ve nada de lo que pasa dentro: solo `input` y `change` en su campo.

use crate::controls::{Popup, ascent_descent, label, measure};
use crate::hooks::DomEvent;
use crate::host::{Key, Modifiers};
use crate::page::Doc;
use crate::paint::Painter;
use crate::view::View;
use rsm_css::values::{FontFamily, GenericFamily, Length, List, Visibility};
use rsm_css::{ComputedStyle, PropertyValue};
use rsm_dom::{Document, NodeId};
use rsm_editing::forms::{self, Kind};
use rsm_editing::moment::{self, MomentType};
use rsm_editing::picker::{Act, Model, Move, Shown};
use rsm_gfx::{BorderSide, BorderStyle, Color, Point, Radii};

/// El selector abierto en un campo de fecha u hora.
pub(crate) struct Open {
    ty: MomentType,
    /// El foco al abrirlo: si se va a otro sitio, se cierra.
    focus: Option<NodeId>,
    /// El valor al abrirlo, que Escape devuelve, y el del ultimo `change`.
    original: String,
    changed: String,
    /// Mes que se ve si se paso de pagina sin cambiar el valor.
    month: Option<i64>,
    /// Parte en la que esta el teclado: la rejilla o una columna.
    section: usize,
    /// Rueda acumulada: una muesca pasa una pagina.
    wheel: f32,
}

impl Open {
    /// El foco sigue donde estaba al abrirlo.
    pub(crate) fn kept(&self, focus: Option<NodeId>) -> bool {
        self.focus == focus
    }
}

/// El campo de `popup` tal como esta, con su selector; `None` si ya no puede tenerlo: se quito,
/// se oculto, se desactivo, cambio de tipo o perdio el foco.
fn model(v: &View, doc: &Document, popup: &Popup) -> Option<Model> {
    let (n, open) = (popup.node, popup.picker.as_ref()?);
    let gone = !doc.is_connected(n) || forms::disabled(doc, n) || doc.attr(n, "readonly").is_some();
    let hidden = v.styles.style(n).is_none_or(|s| s.inherited.visibility != Visibility::Visible);
    if gone || hidden || v.ui.focus != open.focus || v.ui.pointer_lock.is_some() {
        return None;
    }
    let forms = v.shared.forms.borrow();
    let c = forms.get(n)?;
    let Kind::Moment(ty) = c.kind else { return None };
    if ty != open.ty {
        return None;
    }
    let value = c.edit.text();
    let limits = forms::limits(doc, n, moment::Kind::Moment(ty));
    let seconds = moment::wants_seconds(doc.attr(n, "step"), value);
    let utc = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64);
    Some(Model::new(ty, limits, forms.moment_style(), seconds, utc + v.utc_offset_ms, value))
}

/// Lo que se ve del selector de `popup`; `None` si ya no puede verse.
fn shown(v: &View, doc: &Document, popup: &Popup) -> Option<Shown> {
    let model = model(v, doc, popup)?;
    let rect = model.place(v.layout.bounding_client_rect(popup.node)?, v.env.css_size())?;
    let open = popup.picker.as_ref()?;
    Some(model.show(rect, open.month, open.section))
}

pub(crate) fn paint(p: &mut Painter, popup: &Popup) {
    let Some(shown) = shown(p.v, p.doc, popup) else { return };
    let dark = p.v.styles.style(popup.node).is_some_and(|s| s.inherited.color_scheme.use_dark(p.v.env.dark));
    let [paper, ink, muted, edge, over, accent, on_accent] = if dark {
        [(41, 42, 45), (232, 234, 237), (128, 134, 139), (95, 99, 104), (60, 64, 67), (138, 180, 248), (32, 33, 36)]
    } else {
        [(255, 255, 255), (32, 33, 36), (128, 134, 139), (190, 190, 190), (232, 240, 254), (25, 103, 210), (255, 255, 255)]
    }
    .map(|(r, g, b)| Color::rgb(r, g, b));
    let line = |p: &Painter, color| [BorderSide { width: p.line(1.0), color, style: BorderStyle::Solid }; 4];
    // La letra no es la de la pagina: con una suya podria enseñar otras cifras.
    let mut st = (*ComputedStyle::initial()).clone();
    st.set(PropertyValue::font_family(List::one(FontFamily::Generic(GenericFamily::SansSerif))));
    st.set(PropertyValue::font_size(Length(13.0)));
    let shaper = p.v.shared.shaper();
    let (a, d) = ascent_descent(&shaper, &st);
    let q = p.snap(shown.rect);
    let radii = Radii::uniform(4.0 * p.s);
    p.rec.shadow(q, radii, Point::new(0.0, 2.0 * p.s), 8.0 * p.s, 0.0, Color::rgba(0, 0, 0, 70), false);
    p.rec.rounded_rect(q, radii, paper);
    p.rec.border(q, radii, line(p, edge));
    for (i, item) in shown.items.iter().enumerate() {
        let inner = p.snap(item.rect).inflate(-p.s, -p.s);
        let round = Radii::uniform(3.0 * p.s);
        if item.selected {
            p.rec.rounded_rect(inner, round, accent);
        } else if popup.hover == Some(i) && item.act.is_some() {
            p.rec.rounded_rect(inner, round, over);
        }
        if item.today && !item.selected {
            p.rec.border(inner, round, line(p, accent));
        }
        let color = if item.selected {
            on_accent
        } else if item.muted {
            muted
        } else {
            ink
        };
        let x = item.rect.x + ((item.rect.w - measure(&shaper, &st, &item.text)) / 2.0).floor();
        label(p, &st, &item.text, x, item.rect.y + ((item.rect.h - a - d) / 2.0).floor() + a, color);
    }
    if let Some(section) = shown.section {
        let at = p.snap(section);
        p.rec.border(at, Radii::uniform(3.0 * p.s), line(p, edge));
    }
}

impl Doc {
    /// Abre el selector del campo de fecha u hora `n`, si puede tenerlo y cabe.
    pub(crate) fn open_picker(&mut self, n: NodeId) {
        // Ya abierto en ese campo (una pagina llama a `showPicker()` al pulsarlo): sigue como esta.
        if self.view.popup.as_ref().is_some_and(|p| p.node == n && p.picker.is_some()) {
            return;
        }
        self.flush();
        let Some(Kind::Moment(ty)) = self.kind(n) else { return };
        let value = self.view.shared.forms.borrow().get(n).map_or_else(String::new, |c| c.edit.text().to_string());
        let open = Open { ty, focus: self.view.ui.focus, original: value.clone(), changed: value, month: None, section: 0, wheel: 0.0 };
        let popup = Popup { node: n, hover: None, top: 0, picker: Some(open) };
        if shown(&self.view, self.dom.doc(), &popup).is_some() {
            self.view.popup = Some(popup);
            self.view.canvas.stale = true;
        }
    }

    pub(crate) fn picker_open(&self) -> bool {
        self.view.popup.as_ref().is_some_and(|p| p.picker.is_some())
    }

    /// El selector abierto, con lo que hay ahora en su campo.
    fn picker(&mut self) -> Option<(NodeId, Model, &mut Open)> {
        let popup = self.view.popup.as_ref()?;
        let (n, model) = (popup.node, model(&self.view, self.dom.doc(), popup)?);
        Some((n, model, self.view.popup.as_mut()?.picker.as_mut()?))
    }

    /// Cierra el selector cuyo campo ya no puede tenerlo.
    pub(crate) fn sync_picker(&mut self) {
        if !self.picker_open() {
            return;
        }
        self.flush();
        if self.view.popup.as_ref().is_some_and(|p| shown(&self.view, self.dom.doc(), p).is_none()) {
            self.view.popup = None;
            self.view.canvas.stale = true;
        }
    }

    /// Cierra la lista o el selector. Con `commit`, avisa con `change` de lo elegido.
    pub(crate) fn close_popup(&mut self, commit: bool) {
        let Some(popup) = self.view.popup.take() else { return };
        self.view.canvas.stale = true;
        let Some(open) = popup.picker.filter(|_| commit) else { return };
        let value = self.view.shared.forms.borrow().get(popup.node).map(|c| c.edit.text().to_string());
        if value.is_some_and(|v| v != open.changed) {
            self.dispatch(popup.node, DomEvent::Simple("change"));
        }
    }

    /// Pone en el campo lo elegido y avisa con `input`.
    fn picker_set(&mut self, n: NodeId, value: &str) {
        if self.view.shared.forms.borrow_mut().pick_moment(self.dom.doc(), n, value) {
            self.after_edit_as(n, true, DomEvent::Simple("input"));
        }
    }

    /// Una tecla con el selector abierto: ninguna llega a la pagina.
    pub(crate) fn picker_key(&mut self, key: Key, mods: Modifiers) {
        let Some((n, model, open)) = self.picker() else { return self.close_popup(false) };
        if mods.ctrl || mods.alt || mods.meta {
            return;
        }
        let grid = usize::from(model.has_grid());
        let column = open.section >= grid;
        let m = match key {
            Key::Escape => {
                let original = std::mem::take(&mut open.original);
                open.changed.clone_from(&original);
                self.picker_set(n, &original);
                return self.close_popup(false);
            }
            Key::Enter | Key::Space => return self.close_popup(true),
            Key::Tab => {
                // En fecha y hora recorre la rejilla y las columnas antes de salir.
                let next = if mods.shift { open.section.checked_sub(1) } else { Some(open.section + 1) };
                match next.filter(|s| model.ty == MomentType::DateTime && *s < model.sections()) {
                    Some(s) => open.section = s,
                    None => return self.close_popup(true),
                }
                self.view.canvas.stale = true;
                return;
            }
            Key::Left if column => {
                open.section = open.section.saturating_sub(1).max(grid);
                self.view.canvas.stale = true;
                return;
            }
            Key::Right if column => {
                open.section = (open.section + 1).min(model.sections() - 1);
                self.view.canvas.stale = true;
                return;
            }
            Key::Left => Move::Left,
            Key::Right => Move::Right,
            Key::Up => Move::Up,
            Key::Down => Move::Down,
            Key::PageUp => Move::PageUp,
            Key::PageDown => Move::PageDown,
            Key::Home => Move::Home,
            Key::End => Move::End,
            _ => return,
        };
        open.month = None;
        let section = open.section;
        self.view.canvas.stale = true;
        if let Some(value) = model.go(section, m).and_then(|x| model.string(x)) {
            self.picker_set(n, &value);
        }
    }

    /// Un boton del raton con el selector abierto: fuera de el, lo cierra.
    pub(crate) fn picker_press(&mut self, x: f32, y: f32, left: bool) {
        let shown = self.view.popup.as_ref().and_then(|p| shown(&self.view, self.dom.doc(), p));
        let Some(shown) = shown.filter(|s| s.rect.contains(x, y)) else { return self.close_popup(true) };
        let act = shown.at(x, y).map(|(_, act)| act).filter(|_| left);
        let Some((n, model, open)) = self.picker() else { return };
        let value = match act {
            Some(Act::Page(by)) => {
                open.month = Some(open.month.unwrap_or_else(|| model.month()) + by);
                None
            }
            Some(Act::Pick(v)) => {
                (open.month, open.section) = (None, 0);
                Some(v)
            }
            Some(Act::Time(section, v)) => {
                open.section = section;
                Some(v)
            }
            None => None,
        };
        self.view.canvas.stale = true;
        if let Some(value) = value.and_then(|v| model.string(v)) {
            self.picker_set(n, &value);
            // Con la fecha elegida no queda nada que hacer en el calendario.
            if matches!(act, Some(Act::Pick(_))) && model.ty != MomentType::DateTime {
                self.close_popup(true);
            }
        }
    }

    /// La rueda: sobre la rejilla pasa de pagina y sobre una columna la mueve. Fuera no hace nada.
    pub(crate) fn picker_wheel(&mut self, x: f32, y: f32, notches: f32) {
        let shown = self.view.popup.as_ref().and_then(|p| shown(&self.view, self.dom.doc(), p));
        let Some(shown) = shown.filter(|s| s.rect.contains(x, y)) else { return };
        let column = shown.column(x);
        self.view.canvas.stale = true;
        let Some((n, model, open)) = self.picker() else { return };
        open.wheel += notches.clamp(-8.0, 8.0);
        if open.wheel.abs() < 1.0 {
            return;
        }
        let down = open.wheel < 0.0;
        open.wheel = 0.0;
        if let Some(section) = column {
            open.section = section;
            if let Some(value) = model.go(section, if down { Move::Down } else { Move::Up }).and_then(|x| model.string(x)) {
                self.picker_set(n, &value);
            }
        } else if model.has_grid() {
            let (lo, hi) = Model::month_bounds();
            let by = if model.ty == MomentType::Month { 12 } else { 1 } * if down { 1 } else { -1 };
            open.month = Some((open.month.unwrap_or_else(|| model.month()) + by).clamp(lo, hi));
        }
    }

    /// El raton se movio sobre el selector: `false` si no esta sobre el.
    pub(crate) fn picker_hover(&mut self, x: f32, y: f32) -> bool {
        let shown = self.view.popup.as_ref().and_then(|p| shown(&self.view, self.dom.doc(), p));
        let Some(shown) = shown.filter(|s| s.rect.contains(x, y)) else { return false };
        let at = shown.at(x, y).map(|(i, _)| i);
        if let Some(p) = &mut self.view.popup
            && p.hover != at
        {
            p.hover = at;
            self.view.canvas.stale = true;
        }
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
