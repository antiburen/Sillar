//! Los controles nativos de una pagina sin la vista del motor: lo que miden, el texto de sus
//! campos y como se pintan. El motor presta lo que se lee de su vista ([`View`]) y donde se graba
//! ([`Painter`]).
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod controls;
mod moments;
// Las piezas de `sillar-editing` con las rutas que usa este codigo (`crate::forms`...).
use sillar_editing::{fieldtext, forms, moment};
mod util {
    pub(crate) use sillar_editing::util::{collapse, truncate};
    pub(crate) use sillar_engine_paint::color;
}

pub use controls::{
    Bar, Field, FieldTexts, ascent_descent, bars, broken_size, caret_bar, content_box, content_size, edit_caret, field, field_bar, field_caret, label, line,
    measure, natural_size, on_field_bar, paint_bar, paint_bar_in, paint_box, paint_broken, paint_content, paint_meter, paint_scrollbars, raised_line_height,
    scroll_extent, selection_color,
};
pub use moments::part_at;

use sillar_compose::display::Recorder;
use sillar_css::StyleEngine;
use sillar_dom::{Document, NodeId};
use sillar_editing::selection::Selection;
use sillar_gfx::Rect;
use sillar_layout::Layout;
use sillar_text::TextShaper;
use std::cell::RefCell;
use std::rc::Rc;

/// Lo que se lee de la vista del motor, prestado y con sus mismos nombres.
pub struct View<'a> {
    pub ui: Ui<'a>,
    pub shared: Shared<'a>,
    pub styles: &'a StyleEngine,
    pub layout: &'a Layout,
    pub selection: Option<Selection>,
    pub env: Env,
    pub blank: Blank,
}

/// Lo de la interaccion que cambia como se ve un control.
pub struct Ui<'a> {
    pub hover: &'a [NodeId],
    pub focus: Option<NodeId>,
    pub window_focus: bool,
    pub caret_on: bool,
}

/// El estado de los campos y con que se les da forma.
pub struct Shared<'a> {
    pub forms: &'a RefCell<forms::Forms>,
    pub shaper: &'a RefCell<Rc<TextShaper>>,
    pub field_texts: &'a RefCell<FieldTexts>,
}

impl Shared<'_> {
    pub fn shaper(&self) -> Rc<TextShaper> {
        self.shaper.borrow().clone()
    }
}

pub struct Env {
    /// Las barras de desplazamiento no ocupan sitio.
    pub no_scrollbars: bool,
}

pub struct Blank {
    /// Es la vista de un documento en blanco, que pinta la pagina sobre su hueco.
    pub inner: bool,
}

/// Donde se graba un control.
pub struct Painter<'a> {
    pub v: &'a View<'a>,
    pub doc: &'a Document,
    pub rec: &'a mut Recorder,
    /// Pixeles fisicos por px CSS.
    pub s: f32,
}

impl Painter<'_> {
    /// Rectangulo en pixeles fisicos ajustado a la rejilla.
    pub fn snap(&self, r: sillar_layout::Rect) -> Rect {
        sillar_engine_paint::snap(self.s, r)
    }

    /// Como [`Self::snap`], sin ajustar.
    pub fn scaled(&self, r: sillar_layout::Rect) -> Rect {
        sillar_engine_paint::scaled(self.s, r)
    }

    /// Grosor de un borde en pixeles enteros, de al menos uno.
    pub fn line(&self, w: f32) -> f32 {
        sillar_engine_paint::line(self.s, w)
    }
}

/// Texto alternativo reducido a una linea.
pub fn alt_text(s: &str) -> String {
    util::collapse(util::truncate(s, 4096))
}
