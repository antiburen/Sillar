//! Los controles nativos estan en `sillar-engine-controls`; aqui, lo que se les presta de la
//! vista y lo que la cambia o pinta lo que tiene desplegado.

use crate::compose::Space;
use crate::paint::Painter;
use crate::view::View;
use sillar_css::ComputedStyle;
use sillar_css::values::Overflow;
use sillar_dom::{Document, NodeId};
use sillar_editing::forms::Kind;
use sillar_engine_controls as native;
use sillar_gfx::{BorderSide, BorderStyle, Color, Point, Radii, Rect};
use sillar_layout::Rect as LRect;
use std::rc::Rc;

pub(crate) use native::{Bar, Field, FieldTexts, broken_size, content_size, field_bar, line, measure, natural_size, raised_line_height, selection_color};

/// Lo que se presta de la vista.
pub(crate) fn lend(v: &View) -> native::View<'_> {
    native::View {
        ui: native::Ui { hover: &v.ui.hover, focus: v.ui.focus, window_focus: v.ui.window_focus, caret_on: v.ui.caret_on },
        shared: native::Shared { forms: &v.shared.forms, shaper: &v.shared.shaper, field_texts: &v.shared.field_texts },
        styles: &v.styles,
        layout: &v.layout,
        selection: v.selection,
        env: native::Env { no_scrollbars: v.env.no_scrollbars },
        blank: native::Blank { inner: v.blank.inner },
    }
}

/// `f` graba en la lista de `p`.
fn record<R>(p: &mut Painter, f: impl FnOnce(&mut native::Painter) -> R) -> R {
    let v = lend(p.v);
    f(&mut native::Painter { v: &v, doc: p.doc, rec: &mut p.rec, s: p.s })
}

pub(crate) fn scroll_extent(v: &View, doc: &Document, n: NodeId, client: (f32, f32)) -> Option<(f32, f32, f32, (f32, f32))> {
    native::scroll_extent(&lend(v), doc, n, client)
}

pub(crate) fn on_field_bar(v: &View, doc: &Document, n: NodeId, x: f32, y: f32) -> bool {
    native::on_field_bar(&lend(v), doc, n, x, y)
}

pub(crate) fn content_box(v: &View, n: NodeId) -> Option<(LRect, Rc<ComputedStyle>)> {
    native::content_box(&lend(v), n)
}

pub(crate) fn field(v: &View, doc: &Document, n: NodeId, content: LRect, st: &ComputedStyle) -> Option<Field> {
    native::field(&lend(v), doc, n, content, st)
}

pub(crate) fn bars(v: &View, n: NodeId, rect: LRect) -> (Option<Bar>, Option<Bar>) {
    native::bars(&lend(v), n, rect)
}

pub(crate) fn edit_caret(v: &View, doc: &Document) -> Option<(LRect, Color, bool)> {
    native::edit_caret(&lend(v), doc)
}

pub(crate) fn field_caret(v: &View, doc: &Document, n: NodeId) -> Option<(LRect, Color, bool)> {
    native::field_caret(&lend(v), doc, n)
}

pub(crate) fn label(p: &mut Painter, st: &ComputedStyle, text: &str, x: f32, baseline: f32, color: Color) -> f32 {
    record(p, |p| native::label(p, st, text, x, baseline, color))
}

pub(crate) fn paint_box(p: &mut Painter, n: NodeId, kind: Kind, st: &ComputedStyle, r: Rect) -> bool {
    record(p, |p| native::paint_box(p, n, kind, st, r))
}

pub(crate) fn paint_content(p: &mut Painter, n: NodeId, kind: Kind, st: &ComputedStyle, rect: LRect) {
    record(p, |p| native::paint_content(p, n, kind, st, rect))
}

pub(crate) fn paint_broken(p: &mut Painter, rect: LRect, st: &ComputedStyle, alt: Option<&str>) {
    record(p, |p| native::paint_broken(p, rect, st, alt))
}

pub(crate) fn paint_meter(p: &mut Painter, n: NodeId, rect: LRect, st: &ComputedStyle) {
    record(p, |p| native::paint_meter(p, n, rect, st))
}

pub(crate) fn paint_scrollbars(p: &mut Painter, n: NodeId, rect: LRect, st: &ComputedStyle) {
    record(p, |p| native::paint_scrollbars(p, n, rect, st))
}

pub(crate) fn paint_bar(p: &mut Painter, track: LRect, vertical: bool, visible: f32, total: f32, at: f32) {
    record(p, |p| native::paint_bar(p, track, vertical, visible, total, at))
}

pub(crate) fn paint_bar_in(p: &mut Painter, track: LRect, vertical: bool, extent: (f32, f32, f32), colors: (Color, Color)) {
    record(p, |p| native::paint_bar_in(p, track, vertical, extent, colors))
}

pub(crate) fn caret_bar(p: &mut Painter, c: LRect, ink: Color) {
    record(p, |p| native::caret_bar(p, c, ink))
}

/// `scrollTo` de un campo: desplaza su texto. `false` si el nodo no es un campo.
pub(crate) fn scroll_field(v: &mut View, doc: &Document, n: NodeId, to: (f32, f32)) -> bool {
    let client = v.layout.client_rect(n);
    let Some((client_width, width, height, _)) = scroll_extent(v, doc, n, (client.w, client.h)) else { return false };
    let to = (to.0.clamp(0.0, width - client_width), to.1.clamp(0.0, height - client.h));
    let moved = v.shared.forms.borrow_mut().get_mut(n).is_some_and(|c| std::mem::replace(&mut c.scroll, to) != to);
    if moved {
        v.box_scrolled(doc, n);
    }
    true
}

/// La rueda sobre un area de texto. `false` si no tiene a donde ir: es de quien la contiene.
pub(crate) fn wheel_field(v: &mut View, doc: &Document, n: NodeId, dx: f32, dy: f32) -> bool {
    let Some((content, st)) = content_box(v, n) else { return false };
    if matches!(st.layout.overflow_y, Overflow::Hidden | Overflow::Clip) {
        return false;
    }
    let Some(at) = field(v, doc, n, content, &st).map(|f| f.scroll) else { return false };
    scroll_field(v, doc, n, (at.0 + dx, at.1 + dy));
    v.shared.forms.borrow().get(n).is_some_and(|c| c.scroll != at)
}

// --- Lo que flota sobre la pagina ---

/// Lo desplegado y el aviso de validacion, encima de todo.
/// El cursor de un editable: encima de todo, recortado por los contenedores que lo recortan.
fn paint_edit_caret(p: &mut Painter) {
    let v = p.v;
    if v.ui.edit_host.is_none() || !v.ui.caret_on || !v.ui.window_focus {
        return;
    }
    let Some((c, ink, fixed)) = edit_caret(v, p.doc) else { return };
    if fixed {
        p.rec.push_space(Space::Fixed);
    }
    caret_bar(p, c, ink);
    if fixed {
        p.rec.pop();
    }
}

pub(crate) fn paint_overlays(p: &mut Painter) {
    paint_edit_caret(p);
    let (v, doc) = (p.v, p.doc);
    if let Some(popup) = &v.popup {
        crate::picker::paint(p, popup);
    }
    if let Some((n, text)) = &v.bubble
        && let Some(r) = v.layout.bounding_client_rect(*n)
        && let Some(st) = doc.document_element().and_then(|e| v.styles.style(e))
    {
        let mut st = (*st).clone();
        st.set(sillar_css::PropertyValue::font_size(sillar_css::values::Length(13.0)));
        let shaper = v.shared.shaper();
        let (lh, base) = line(&shaper, &st);
        let w = measure(&shaper, &st, text) + 20.0;
        let (vw, _) = v.env.css_size();
        let b = LRect::new(r.x.min(vw - w).max(0.0), r.bottom() + 4.0, w, lh + 14.0);
        let q = p.snap(b);
        let radii = Radii::uniform(4.0 * p.s);
        p.rec.shadow(q, radii, Point::new(0.0, 2.0 * p.s), 8.0 * p.s, 0.0, Color::rgba(0, 0, 0, 70), false);
        p.rec.rounded_rect(q, radii, Color::WHITE);
        p.rec.border(q, radii, [BorderSide { width: 1.0, color: Color::rgb(190, 190, 190), style: BorderStyle::Solid }; 4]);
        label(p, &st, text, b.x + 10.0, b.y + 7.0 + base, Color::rgb(32, 33, 36));
    }
}
