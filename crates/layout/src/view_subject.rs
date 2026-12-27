//! Lo que una linea de vista (scroll-animations-1 3) necesita del diseno: donde esta la caja en
//! el contenido del contenedor que la desplaza, la zona visible y lo `sticky` que la mueve.

use crate::Layout;
use crate::fragment::frag_flag;
use crate::geom::Rect;
use crate::query::Sticky;
use crate::tree::NONE;
use sillar_dom::NodeId;

/// Una caja vista desde su contenedor de desplazamiento, en coordenadas del borde de este y sin
/// desplazamiento, transformaciones ni `sticky` (lo `relative` si cuenta).
pub struct ViewSubject {
    pub scroller: NodeId,
    pub area: Rect,
    /// La zona visible del contenedor: su caja de relleno.
    pub port: Rect,
    /// Las reglas `sticky` que la mueven: la suya y las de sus ancestros.
    pub sticky: Vec<Sticky>,
}

impl Layout {
    /// La caja de `node` en su contenedor de desplazamiento mas cercano por bloques contenedores
    /// (`root` para el del documento). `None` si no tiene caja o el desplazamiento no la mueve
    /// (`position: fixed`).
    pub fn view_subject(&self, node: NodeId, root: NodeId) -> Option<ViewSubject> {
        let (g, rects) = self.local_rects(node)?;
        let mut found: Option<(u32, Rect)> = None;
        let mut sticky = Vec::new();
        for (piece, rect) in rects {
            let (mut x, mut y, mut k) = (0.0, 0.0, piece);
            loop {
                let p = g.placed[k as usize];
                let f = self.frag_in(g, k);
                // La propia caja no se desplaza a si misma; la de sus lineas si puede.
                let own = self.tree.b(f.bx).node == Some(node);
                if p.parent == NONE || (!own && (f.flags & frag_flag::VIEWPORT != 0 || (self.scrolls_boxes(f.bx) && self.tree.b(f.bx).node.is_some()))) {
                    break;
                }
                if f.flags & frag_flag::FIXED != 0 {
                    return None;
                }
                if found.is_none()
                    && let Some((rule, _, _)) = self.sticky_rule(g, k)
                {
                    sticky.push(rule);
                }
                (x, y, k) = (x + p.x, y + p.y, p.parent);
            }
            let r = rect.shift(x, y);
            found = Some(match found {
                None => (k, r),
                Some((k, a)) => {
                    let (left, top) = (a.x.min(r.x), a.y.min(r.y));
                    (k, Rect::new(left, top, a.right().max(r.right()) - left, a.bottom().max(r.bottom()) - top))
                }
            });
        }
        let (at, area) = found?;
        let f = self.frag_in(g, at);
        let scroller = if f.flags & frag_flag::VIEWPORT != 0 || g.placed[at as usize].parent == NONE { root } else { self.tree.b(f.bx).node? };
        Some(ViewSubject { scroller, area, port: f.padding_box(), sticky })
    }
}
