//! Raices aparte: descendientes de un elemento reemplazado que se colocan dentro de el como un
//! documento pequeno (el `<foreignObject>` de un SVG). Que elementos son lo dice el integrador
//! ([`ReplacedContent::islands`](crate::ReplacedContent::islands)), y donde va y cuanto mide cada
//! uno, tambien ([`Layout::set_island`]): el layout los coloca, los deja fuera de la lista de
//! pintado general y los pinta y apunta por separado.
//!
//! Cada uno es bloque contenedor de todo lo suyo (tambien de lo fijo) y un contexto de apilamiento.
//! Sus cajas son hijas de la de quien lo aloja, asi que las consultas de geometria los ven donde
//! estan, y un cambio dentro solo rehace lo suyo.

use crate::Layout;
use crate::Rect;
use crate::fragment::{Frag, Link};
use crate::geom::Affine;
use crate::paint::PaintItem;
use crate::query::Hit;
use crate::tree::flag::ISLAND;
use sillar_dom::NodeId;

/// Donde va una raiz aparte.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Island {
    pub width: f32,
    pub height: f32,
    /// De las coordenadas de la raiz (desde su esquina) a las de la caja de contenido de quien la
    /// aloja.
    pub matrix: Affine,
}

impl Layout {
    /// Hay alguna raiz aparte.
    pub fn has_islands(&self) -> bool {
        !self.tree.islands.is_empty()
    }

    /// Las raices aparte que tienen caja: su nodo, el de quien la aloja y el ancho y alto de la
    /// caja de contenido de este, a los que hay que responder con [`Layout::set_island`].
    pub fn islands(&self) -> Vec<(NodeId, NodeId, (f32, f32))> {
        if self.tree.islands.is_empty() {
            return Vec::new();
        }
        let mut boxes: Vec<u32> = self.tree.islands.iter().copied().collect();
        boxes.sort_unstable();
        let g = self.geo();
        boxes
            .into_iter()
            .filter_map(|b| {
                let x = self.tree.b(b);
                let host = x.host;
                let size = g.fragments(host).next().map(|i| self.frag_in(g, i).content_box())?;
                Some((x.node?, self.tree.b(host).node?, (size.w, size.h)))
            })
            .collect()
    }

    /// Fija donde va la raiz de `node`. `true` si cambia: hay que llamar otra vez a
    /// [`Layout::update`].
    pub fn set_island(&mut self, node: NodeId, island: Island) -> bool {
        let Some(b) = self.tree.box_of(node).filter(|&b| self.tree.b(b).is(ISLAND)) else { return false };
        if self.tree.island_places.insert(node, island) == Some(island) {
            return false;
        }
        self.tree.invalidate_up(b);
        self.stale = true;
        true
    }

    /// El primer fragmento de la raiz de `node`, si esta colocada.
    fn island_frag(&self, node: NodeId) -> Option<u32> {
        let b = self.tree.box_of(node).filter(|&b| self.tree.b(b).is(ISLAND))?;
        self.geo().fragments(b).next()
    }

    /// La lista de pintado de la raiz de `node`, en sus coordenadas. Vacia si no tiene.
    pub fn paint_island(&self, node: NodeId) -> Vec<PaintItem> {
        self.island_frag(node).map_or_else(Vec::new, |i| self.build_paint_from(i).items)
    }

    /// Lo que hay en la raiz de `node` bajo un punto del viewport; `None` si el punto no cae sobre
    /// nada suyo. Los parametros son los de [`Layout::hit_test_where`].
    pub fn hit_island(&self, node: NodeId, x: f32, y: f32, within: &dyn Fn(&PaintItem, (f32, f32)) -> bool, accept: &dyn Fn(NodeId) -> bool) -> Option<Hit> {
        let i = self.island_frag(node)?;
        let (px, py) = self.to_viewport(self.geo(), i).inverse()?.apply(x, y);
        let list = self.build_paint_from(i).items;
        self.hit_in(&list, (px, py), within, accept)
    }

    /// Un rectangulo del viewport en las coordenadas de la raiz de `node`. `None` si esta girada o
    /// sesgada, que no hay rectangulo que valga.
    pub fn in_island_space(&self, node: NodeId, r: Rect) -> Option<Rect> {
        let m = self.to_viewport(self.geo(), self.island_frag(node)?);
        (m.b == 0.0 && m.c == 0.0).then(|| m.inverse()).flatten().map(|m| m.bounds(r))
    }

    /// La transformacion que el anfitrion pone a la raiz aparte de la caja `b`.
    pub(crate) fn island_matrix(&self, b: u32) -> Option<Affine> {
        if self.tree.islands.is_empty() || !self.tree.b(b).is(ISLAND) {
            return None;
        }
        self.tree.b(b).node.and_then(|n| self.tree.island_places.get(&n)).map(|i| i.matrix)
    }
}

impl crate::engine::Engine<'_> {
    /// Coloca las raices aparte que aloja la caja `b`, cuyo fragmento es `f`.
    pub(crate) fn place_islands(&mut self, b: u32, f: &mut Frag) {
        if self.t.islands.is_empty() {
            return;
        }
        let content = f.content_box();
        let mut kids = Vec::new();
        for k in self.t.b(b).raw.clone() {
            let x = self.t.b(k);
            let Some(place) = x.node.filter(|_| x.is(ISLAND)).and_then(|n| self.t.island_places.get(&n)).copied() else {
                continue;
            };
            let (w, h) = (place.width.clamp(0.0, crate::MAX_LEN), place.height.clamp(0.0, crate::MAX_LEN));
            let cs = crate::fragment::Constraint::new(w, w, Some(h)).height(Some(h));
            kids.push(Link { frag: self.layout(k, &cs), x: content.x, y: content.y });
        }
        if !kids.is_empty() {
            f.kids = kids.into();
        }
    }
}
