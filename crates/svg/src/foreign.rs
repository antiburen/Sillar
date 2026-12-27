//! `<foreignObject>`: el HTML que un SVG lleva dentro. Aqui no se maqueta ni se pinta: se dice que
//! elementos son y donde cae cada uno ([`foreign_objects`], [`foreign_places`]), y lo que el
//! integrador haya pintado de cada uno ([`Pictures::foreign`](crate::Pictures)) se inserta en su
//! sitio entre sus hermanos, con las transformaciones, la opacidad, los recortes, las mascaras y
//! los filtros que le toquen.
//!
//! Lo que no se dibuja donde esta (`<defs>`, `<pattern>`, `<mask>`, `<clipPath>`, `<marker>`,
//! `<symbol>`) no cuenta, y lo que repite un `<use>` o un `<feImage>` sale sin ello: ahi estan los
//! ciclos, y las imagenes de otro origen que acabarian en un filtro.

use crate::limits::MAX_SVG_ITEMS;
use crate::util;
use crate::{Hidden, MAX_DEPTH, Renderer, State, fit, length, magnification, view_box};
use sillar_css::StyleEngine;
use sillar_dom::{Document, Namespace, NodeId};
use sillar_gfx::{Color, DisplayList, Item, Rect, Transform};
use sillar_text::TextShaper;

/// Los `<foreignObject>` que dibuja el `<svg>` `svg`, en orden de documento. No baja dentro de
/// ellos: lo que tengan lo lleva quien los maquete.
pub fn foreign_objects(doc: &Document, svg: NodeId) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut stack = vec![(svg, 0)];
    let mut seen = 0;
    while let Some((n, depth)) = stack.pop() {
        seen += 1;
        if seen > MAX_SVG_ITEMS {
            break;
        }
        let Some(e) = doc.element(n).filter(|e| e.namespace == Namespace::Svg) else { continue };
        match e.name.as_str().as_ref() {
            "foreignObject" => found.push(n),
            "svg" | "g" | "a" | "switch" if depth <= MAX_DEPTH => {
                let at = stack.len();
                stack.extend(doc.children(n).map(|c| (c, depth + 1)));
                stack[at..].reverse();
            }
            _ => {}
        }
    }
    found
}

/// Donde va un `<foreignObject>`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForeignPlace {
    pub node: NodeId,
    pub width: f32,
    pub height: f32,
    /// De sus coordenadas (desde su esquina) a las de la caja de contenido del `<svg>` mas externo.
    pub matrix: Transform,
}

/// El sitio de cada `<foreignObject>` que se dibuja en el `<svg>` `svg` con una caja de `size` px.
/// Los de medida nula tambien: su contenido se maqueta y se puede medir.
pub fn foreign_places(doc: &Document, styles: Option<(&StyleEngine, &Hidden)>, shaper: &TextShaper, svg: NodeId, (w, h): (f32, f32)) -> Vec<ForeignPlace> {
    let mut r = Renderer::detached(doc, styles, shaper, (w, h));
    let color = r.styles.and_then(|s| s.style(svg)).map_or(Color::BLACK, |s| util::color(s.resolve_color(&s.text.color)));
    let st = r.state_from(svg, &State::new(color), true);
    let mut t = magnification(doc, svg).unwrap_or(Transform::IDENTITY);
    if let Some(vb) = view_box(r.attr(svg, "viewBox")) {
        t = t.pre(&fit(vb, w, h, r.attr(svg, "preserveAspectRatio")));
        r.view = (vb.w, vb.h);
    }
    let mut out = Vec::new();
    for c in doc.children(svg) {
        r.foreign_at(c, &st, t, 1, &mut out);
    }
    out
}

impl Renderer<'_> {
    /// Sigue el recorrido del pintado hasta los `<foreignObject>` de `n`.
    fn foreign_at(&mut self, n: NodeId, up: &State, t: Transform, depth: usize, out: &mut Vec<ForeignPlace>) {
        let doc = self.doc;
        let Some(e) = doc.element(n).filter(|e| e.namespace == Namespace::Svg) else { return };
        if depth > MAX_DEPTH || self.items > MAX_SVG_ITEMS {
            return;
        }
        self.items += 1;
        let name = e.name.as_str();
        if !matches!(&*name, "svg" | "g" | "a" | "switch" | "foreignObject")
            || self.excluded(n)
            || self.prop(n, "display").is_some_and(|v| v.trim() == "none")
            || self.displayed_none(n, self.styles.and_then(|s| s.style(n)).as_deref())
        {
            return;
        }
        let st = self.state(n, up);
        let t = t.pre(&self.own_transform(n));
        match &*name {
            "switch" => {
                if let Some(c) = self.chosen(n) {
                    self.foreign_at(c, &st, t, depth + 1, out);
                }
            }
            "foreignObject" => {
                let r = self.foreign_rect(n, st.font_size);
                out.push(ForeignPlace { node: n, width: r.w.max(0.0), height: r.h.max(0.0), matrix: t.pre(&Transform::translate(r.x, r.y)) });
            }
            _ => {
                let (old, mut t) = (self.view, t);
                if &*name == "svg" {
                    let dim = |a: &str, base: f32| self.prop(n, a).and_then(|v| length(&v, base, st.font_size)).unwrap_or(base);
                    let (w, h) = (dim("width", old.0), dim("height", old.1));
                    t = t.pre(&Transform::translate(self.len(n, "x", old.0, st.font_size), self.len(n, "y", old.1, st.font_size)));
                    self.view = (w, h);
                    if let Some(vb) = view_box(self.attr(n, "viewBox")) {
                        t = t.pre(&fit(vb, w, h, self.attr(n, "preserveAspectRatio")));
                        self.view = (vb.w, vb.h);
                    }
                }
                for c in doc.children(n) {
                    self.foreign_at(c, &st, t, depth + 1, out);
                }
                self.view = old;
            }
        }
    }

    /// La caja que declara el `<foreignObject>` `n`, en las coordenadas en que esta.
    pub(super) fn foreign_rect(&self, n: NodeId, em: f32) -> Rect {
        let at = |name: &str, base: f32| self.len(n, name, base, em);
        Rect::new(at("x", self.view.0), at("y", self.view.1), at("width", self.view.0), at("height", self.view.1))
    }

    /// Inserta en lo que se dibuja la lista que el integrador pinto de un `<foreignObject>`.
    pub(crate) fn splice(&mut self, list: &DisplayList) {
        let fonts: Vec<_> = list.fonts.iter().map(|f| self.out.font(f)).collect();
        let images: Vec<_> = list.images.iter().map(|i| self.out.image(i)).collect();
        for item in &list.items {
            let mut item = item.clone();
            match &mut item {
                Item::Glyphs { font, .. } => *font = fonts.get(font.0 as usize).copied().unwrap_or_default(),
                Item::Image { image, .. } | Item::Pattern { image, .. } => *image = images.get(image.0 as usize).copied().unwrap_or_default(),
                _ => {}
            }
            self.out.push(item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Pictures, document, render};
    use sillar_gfx::{Builder, Rect};
    use std::sync::Arc;

    const SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50">
        <defs><foreignObject id="hidden" width="1" height="1"/></defs>
        <pattern><foreignObject width="1" height="1"/></pattern>
        <g transform="translate(10 0)"><svg x="5" y="5" width="20" height="10" viewBox="0 0 10 5">
            <foreignObject id="a" x="1" y="2" width="3" height="4"><svg><foreignObject/></svg></foreignObject></svg></g>
        <g display="none"><foreignObject id="off"/></g>
        <switch><foreignObject id="no" requiredExtensions="x:y"/><foreignObject id="b" width="50%"/></switch>
        <use href="#a"/>
        <rect x="90" width="10" height="10"/></svg>"##;

    fn named<'a>(doc: &'a Document, nodes: impl IntoIterator<Item = NodeId> + 'a) -> Vec<&'a str> {
        nodes.into_iter().map(|n| doc.attr(n, "id").unwrap_or("?")).collect()
    }

    #[test]
    fn which_foreign_objects_there_are_and_where() {
        let (doc, root) = document(SVG).unwrap();
        assert_eq!(named(&doc, foreign_objects(&doc, root)), ["a", "off", "no", "b"]);
        let shaper = TextShaper::new(Arc::new(sillar_text::FontDb::system(16 << 20)), 1 << 16);
        let places = foreign_places(&doc, None, &shaper, root, (200.0, 100.0));
        assert_eq!(named(&doc, places.iter().map(|p| p.node)), ["a", "b"]);
        let a = places[0];
        assert_eq!((a.width, a.height), (3.0, 4.0));
        // viewBox (x2), translate(10), el <svg> en (5, 5) con su viewBox (x2) y x, y del objeto.
        assert_eq!(a.matrix, Transform::new(4.0, 0.0, 0.0, 4.0, 34.0, 18.0));
        assert_eq!((places[1].width, places[1].height), (50.0, 0.0));
    }

    #[test]
    fn what_was_painted_goes_in_its_place_and_not_in_a_use() {
        let (doc, root) = document(SVG).unwrap();
        let a = foreign_objects(&doc, root)[0];
        let shaper = TextShaper::new(Arc::new(sillar_text::FontDb::system(16 << 20)), 1 << 16);
        let mut own = Builder::new();
        own.rect(Rect::new(0.0, 0.0, 7.0, 7.0), Color::BLACK);
        let mut pics = Pictures::default();
        let empty = render(&doc, None, &shaper, root, (100.0, 50.0), None, &mut pics);
        pics.foreign.insert(a, Arc::new(own.finish()));
        let list = render(&doc, None, &shaper, root, (100.0, 50.0), None, &mut pics);
        let sevens = |l: &DisplayList| l.items.iter().filter(|i| matches!(i, Item::Rect { rect, .. } if rect.w == 7.0)).count();
        assert_eq!((sevens(&empty), sevens(&list), pics.foreign.len()), (0, 1, 1));
    }
}
