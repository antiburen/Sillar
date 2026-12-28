//! El hueco de un marco que muestra un documento en blanco: que parte de la caja ocupa, como se
//! pinta su contenido en la lista de quien lo contiene y como se pasa de un punto de este al de
//! dentro.
//!
//! El documento de dentro graba su propia lista (con su vista, ver `script/frameview.rs`) y la
//! pagina la copia bajo el hueco, con los recortes, transformaciones y capas que tenga abiertos
//! el elemento. Solo se vuelve a grabar la pagina cuando lo de dentro se ve distinto.

use super::Painter;
use crate::controls;
use crate::page::Doc;
use crate::selection::Selection;
use crate::view::View;
use sillar_css::ComputedStyle;
use sillar_dom::{Document, NodeId};
use sillar_editing::ime::About;
use sillar_engine_paint::content_radii;
use sillar_gfx::{Color, IRect};
use sillar_layout::{PaintItem, PaintKind, Rect};
use std::collections::HashSet;
use std::time::Instant;

/// Lo que una vista sabe de pintar los documentos en blanco, suyos o el que es.
#[derive(Default)]
pub(crate) struct Blank {
    /// Alguno cambio desde la ultima vuelta, o alguna vez tuvo contenido.
    pub dirty: bool,
    content: bool,
    /// Pasadas de layout y estilo de la pagina en la ultima vuelta: un hueco pudo cambiar.
    seen: (u64, u64),
    /// Alguno de los pintados se anima.
    pub animating: bool,
    /// Marcos que ya muestran otra cosa que su documento inicial.
    pub elsewhere: HashSet<NodeId>,
    /// En la vista de un documento en blanco: cuantas veces cambio lo que se ve de el, y si su
    /// esquema de color es el oscuro.
    pub picture: u32,
    dark: bool,
    /// Lo de `CSS.highlights` de los documentos en blanco de dentro, por los elementos que llevan
    /// a cada uno.
    pub highlights: sillar_engine_highlight::Frames,
    /// En la vista de un documento en blanco: donde va su cursor, o el de uno de dentro. Lo pinta
    /// la pagina sobre su hueco, para que parpadear no la regrabe a ella.
    pub caret: Option<(Rect, Color)>,
    pub inner: bool,
    /// Lo mismo para lo que se escribe, haya o no cursor (con texto seleccionado no lo hay): donde
    /// pone el IME sus candidatos, y si es una contrasena.
    pub typing: Option<(Rect, About)>,
}

impl Blank {
    /// Algo en un documento en blanco cambio.
    pub(crate) fn changed(&mut self) {
        (self.dirty, self.content) = (true, true);
    }
}

fn dark(st: Option<&ComputedStyle>, env: bool) -> bool {
    st.is_some_and(|s| s.inherited.color_scheme.use_dark(env))
}

/// El contenido del marco `n`, cuya caja de contenido es la de `i`, debajo de su hueco.
pub(super) fn paint(p: &mut Painter, n: NodeId, i: &PaintItem, st: &ComputedStyle) {
    let v = p.v;
    if v.blank.elsewhere.contains(&n) {
        return;
    }
    let Some((document, child)) = v.frames.get(&n) else { return };
    let r = p.snap(i.rect);
    if r.w <= 0.0 || r.h <= 0.0 || !p.rec.visible(&r) {
        return;
    }
    // Como Chrome: transparente salvo que su esquema de color no sea el del elemento.
    let inner = dark(child.root.and_then(|r| child.styles.style(r)).as_deref(), child.env.dark);
    let backdrop = (inner != dark(Some(st), v.env.dark)).then(|| if inner { Color::rgb(18, 18, 18) } else { Color::WHITE });
    let frame = child.canvas.frame.as_ref().filter(|f| !f.marks.is_empty());
    let caret = child.blank.caret.filter(|_| !v.blank.inner && v.ui.focus == Some(n) && v.ui.caret_on && v.ui.window_focus);
    if backdrop.is_none() && frame.is_none() && caret.is_none() {
        return;
    }
    p.rec.push_clip(r, content_radii(st, i.rect, p.s));
    if let Some(color) = backdrop {
        p.rec.rect(r, color);
    }
    if let Some(f) = frame {
        let id = u64::from(*document) << 32 | u64::from(child.blank.picture);
        // La foto del marco esta en sus pixeles de pantalla; el papel tiene los suyos.
        let k = if v.printing { p.s / child.env.px() } else { 1.0 };
        p.rec.embed(&f.list, r, (k, k), id);
    }
    if let Some((c, ink)) = caret {
        controls::caret_bar(p, Rect::new(i.rect.x + c.x, i.rect.y + c.y, c.w, c.h), ink);
    }
    p.rec.pop();
}

/// El punto `(x, y)` de la ventana de `v`, en px CSS, en las coordenadas del documento del marco
/// `n`, si cae en su hueco. Deshace las transformaciones abiertas, como la prueba de impacto, que
/// es la que juzga los recortes y lo que hay encima.
pub(crate) fn frame_point(v: &View, n: NodeId, x: f32, y: f32, inside: bool) -> Option<(f32, f32)> {
    let mut spaces = vec![Some((x, y))];
    for i in v.layout.paint() {
        let at = spaces.last().copied().flatten();
        match i.kind {
            PaintKind::PushTransform(m) => spaces.push(at.and_then(|p| m.inverse().map(|m| m.apply(p.0, p.1)))),
            PaintKind::PopTransform => drop(spaces.pop()),
            PaintKind::Replaced if v.layout.paint_source(i).is_some_and(|s| s.0 == n) => {
                return at.filter(|p| !inside || i.rect.contains(p.0, p.1)).map(|p| (p.0 - i.rect.x, p.1 - i.rect.y));
            }
            _ => {}
        }
    }
    None
}

impl View {
    /// Entrega a la vista del documento en blanco del marco `n` lo suyo de `CSS.highlights`.
    pub(crate) fn hand_highlights(&mut self, n: NodeId) {
        let Some((_, child)) = self.frames.get_mut(&n) else { return };
        let (own, deeper) = sillar_engine_highlight::under(&self.blank.highlights, n);
        if child.custom_highlights != own {
            child.custom_highlights = own;
            child.canvas.stale = true;
        }
        if child.blank.highlights != deeper {
            child.blank.highlights = deeper;
            child.blank.changed();
        }
    }

    /// Pone al dia la lista de la vista de un documento en blanco, `doc`.
    pub(crate) fn prepare_picture(&mut self, doc: &Document, selection: Option<Selection>, now: Instant) {
        // Un script pudo moverla sin que la vista lo sepa.
        if selection != self.selection {
            (self.selection, self.canvas.stale) = (selection, true);
        }
        self.flush(doc, now);
        self.update_timelines(doc, now);
        self.blank.caret = self.inner_caret(doc);
        self.blank.typing = self.typing_at(doc);
        if !self.canvas.stale && self.canvas.frame.is_some() {
            return;
        }
        let old = self.canvas.frame.clone();
        self.record(doc, now);
        let inner = dark(self.root.and_then(|r| self.styles.style(r)).as_deref(), self.env.dark);
        let Some(new) = &self.canvas.frame else { return };
        let full = IRect::new(0, 0, new.width as i32, new.height as i32);
        let changed = inner != self.blank.dark
            || match &old {
                None => !new.marks.is_empty(),
                Some(o) => (o.width, o.height) != (new.width, new.height) || !crate::display::damage(&o.marks, &new.marks, (0, 0), full).is_empty(),
            };
        self.blank.dark = inner;
        if changed {
            self.blank.picture = self.blank.picture.wrapping_add(1);
        }
    }
}

impl View {
    /// El cursor de este documento, si es el que escribe, o el del marco de dentro con el foco.
    fn inner_caret(&self, doc: &Document) -> Option<(Rect, Color)> {
        let inside = self.ui.focus.and_then(|n| Some((n, self.frames.get(&n)?.1.blank.caret?)));
        if let Some((n, (c, ink))) = inside {
            let (hole, c) = self.on_frame(n, c)?;
            return hole.contains(c.x, c.y).then_some((c, ink));
        }
        if let Some(n) = self.writable_field(doc) {
            return controls::field_caret(self, doc, n).filter(|c| !c.2).map(|(c, ink, _)| (c, ink));
        }
        self.writes(doc).then(|| controls::edit_caret(self, doc)).flatten().map(|(c, ink, _)| (c, ink))
    }

    /// El campo de texto con el foco, si admite que se escriba en el.
    fn writable_field(&self, doc: &Document) -> Option<NodeId> {
        let n = self.ui.focus.filter(|&n| self.shared.forms.borrow().kind(n).is_some_and(crate::forms::Kind::is_text))?;
        (!crate::forms::disabled(doc, n) && doc.attr(n, "readonly").is_none()).then_some(n)
    }

    /// Lo que se teclea entra en lo editable de este documento, donde esta la seleccion.
    fn writes(&self, doc: &Document) -> bool {
        let Some(host) = self.selection.and_then(|s| crate::editable::editing_host(doc, s.focus.node)) else { return false };
        match self.ui.focus {
            Some(f) => self.shared.forms.borrow().kind(f).is_none() && crate::editable::editing_host(doc, f) == Some(host),
            None => doc.design_mode,
        }
    }

    /// Donde entra lo que se teclea, en este documento o en el del marco de dentro con el foco, y lo
    /// que puede saber de ello el metodo de entrada.
    pub(crate) fn typing_at(&self, doc: &Document) -> Option<(Rect, About)> {
        if let Some((n, child)) = self.ui.focus.and_then(|n| Some((n, &self.frames.get(&n)?.1))) {
            let (r, about) = child.blank.typing.clone()?;
            return self.on_frame(n, r).map(|x| (x.1, about));
        }
        if let Some(n) = self.writable_field(doc) {
            return controls::field_caret(self, doc, n).map(|c| (c.0, self.about(doc, n)));
        }
        let s = self.selection.filter(|_| self.writes(doc))?;
        sillar_editing::caret::caret_rect(doc, &self.layout, s.focus).map(|r| (r, self.about(doc, s.focus.node)))
    }

    /// Ver [`sillar_editing::ime::about`].
    pub(crate) fn about(&self, doc: &Document, n: NodeId) -> About {
        sillar_editing::ime::about(doc, &self.styles, &self.shared.forms.borrow(), n, self.selection)
    }

    /// El hueco del marco `n` y `r`, de la vista de su documento, en las coordenadas de esta.
    fn on_frame(&self, n: NodeId, r: Rect) -> Option<(Rect, Rect)> {
        let of_n = |i: &&PaintItem| matches!(i.kind, PaintKind::Replaced) && self.layout.paint_source(i).is_some_and(|s| s.0 == n);
        let b = self.layout.paint().iter().find(of_n)?.rect;
        Some((b, Rect::new(b.x + r.x, b.y + r.y, r.w, r.h)))
    }

    /// El elemento con foco es un marco en blanco con cursor.
    pub(crate) fn frame_caret(&self) -> bool {
        self.ui.focus.and_then(|n| self.frames.get(&n)).is_some_and(|f| f.1.blank.caret.is_some())
    }
}

impl Doc {
    /// Antes de pintar: los documentos en blanco de los marcos ponen al dia lo que se ve de
    /// ellos. Solo si alguno cambio o se anima, o si la pagina pudo mover sus huecos; mientras
    /// ninguno tenga contenido no cuesta nada.
    pub(crate) fn prepare_blank_frames(&mut self) {
        let v = &mut self.view;
        let passes = (v.layout_passes, v.style_gen);
        // Con el teclado dentro tambien: un script puede mover el cursor sin cambiar nada mas.
        let typing = v.ui.focus.is_some_and(|n| v.frames.contains_key(&n));
        if !v.blank.content || !(v.blank.dirty || v.blank.animating || v.blank.seen != passes || typing) {
            return;
        }
        (v.blank.dirty, v.blank.seen) = (false, passes);
        self.js(|w| w.prepare_blank_frames());
        let v = &mut self.view;
        let mut animating = false;
        for f in v.frames.values_mut() {
            animating |= f.1.blank.picture != 0 && f.1.animating();
        }
        v.blank.animating = animating;
    }
}
