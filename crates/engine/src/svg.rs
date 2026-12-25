//! El enganche del motor con `rsm-svg`: lo que un SVG toma de la pagina y el afinado de lo que
//! encontro el layout.

pub(crate) use rsm_svg::{
    Clip, Hidden, MAX_TRACKED_USES, Pictures, Reference, Stage, SvgSize, html_clip, html_filter, html_mask, natural_size, needs_hidden_styles,
    page_hidden_styles, parse_color, path_contains, render, sprites, stages,
};

use crate::view::{Shared, View, allowed};
use rsm_dom::{Document, NodeId};
use rsm_engine_svg::Page;
use rsm_layout::{Hit, PaintItem};
use rsm_url::Url;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// La pagina de `v` para lo que se pregunta de un `<svg>` en linea ya colocado.
pub(crate) fn page<'a>(v: &'a View, doc: &'a Document) -> Page<'a> {
    Page { doc, styles: &v.styles, hidden: &v.svg_hidden.1, layout: &v.layout, shaper: v.shared.shaper(), resources: &*v.shared }
}

/// Afina lo que encontro el layout en el punto `at`: hasta las formas de un `<svg>` en linea y, si
/// la de debajo es un `<foreignObject>`, hasta lo que tenga dentro.
pub(crate) fn refine(v: &View, doc: &Document, mut h: Hit, at: (f32, f32), within: &Within, accept: &dyn Fn(NodeId) -> bool) -> Hit {
    for _ in 0..=rsm_layout::limits::MAX_ISLAND_DEPTH {
        h = page(v, doc).refine(h, crate::paint::padding_box, crate::paint::content_box);
        let Some(inner) = v.layout.hit_island(h.element, at.0, at.1, within, accept) else { break };
        h = inner;
    }
    h
}

/// Si un punto cae donde deja ver el `clip-path` de lo pintado.
type Within<'a> = dyn Fn(&PaintItem, (f32, f32)) -> bool + 'a;

impl rsm_svg::Resources for Shared {
    fn language(&self) -> String {
        self.language.borrow().clone()
    }

    fn base(&self) -> Url {
        Shared::base(self)
    }

    fn node_image(&self, n: NodeId) -> Option<(Rc<str>, bool, Option<SvgSize>)> {
        let (i, status, natural) = Shared::node_image(self, n)?;
        let natural = natural.map(|s| SvgSize { width: s.width, height: s.height, ratio: s.aspect_ratio });
        Some((i.key, status == crate::images::Status::Ready, natural))
    }

    fn image(&self, url: &str) -> Option<(bool, Option<SvgSize>)> {
        self.images.borrow().info(url).map(|(status, natural)| (status == crate::images::Status::Ready, natural))
    }

    fn readable(&self, url: &str) -> bool {
        self.images.borrow().origin_clean(url)
    }

    fn bitmap(&self, url: &str, w: f32, h: f32) -> Option<Arc<rsm_gfx::Image>> {
        self.images.borrow_mut().bitmap(url, w, h)
    }

    fn allowed(&self, url: &Url) -> bool {
        allowed(url)
    }

    fn sprites(&self) -> &RefCell<sprites::Sprites> {
        &self.sprites
    }
}
