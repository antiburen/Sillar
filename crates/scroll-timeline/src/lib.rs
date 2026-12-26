//! Lineas de tiempo de desplazamiento (scroll-animations-1): que caja sigue cada animacion de
//! `animation-timeline` y que fraccion de su recorrido lleva. El muestreo es de `rsm-anim` y la
//! geometria de `rsm-layout`; aqui solo se unen.
//!
//! Interno del motor: se llama una vez por fotograma, con estilos y diseno al dia.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use rsm_anim::anim::{Animations, TimelineState};
use rsm_css::values::{AnimationTimeline, Scroller, TimelineAxis};
use rsm_css::{ComputedStyle, PseudoElement, StyleEngine};
use rsm_dom::{Document, NodeId};
use rsm_layout::Layout;
use std::rc::Rc;

/// Lo que hace falta para encontrar y medir las lineas.
pub struct Page<'a> {
    pub doc: &'a Document,
    pub styles: &'a StyleEngine,
    pub layout: &'a Layout,
    /// El elemento raiz, que representa al desplazamiento del documento.
    pub root: NodeId,
}

/// Mide la linea de cada animacion ligada. Devuelve `true` si alguna se ha movido y hay que
/// volver a aplicar las animaciones. Cuesta lo que las ligadas que haya.
pub fn update(anims: &mut Animations, page: &Page) -> bool {
    anims.update_timelines(&mut |node, pseudo, timeline| page.state(node, pseudo, timeline))
}

/// Para imprimir: las que siguen el desplazamiento del documento no estan activas en papel.
/// Devuelve si habia alguna; [`Animations::show_timelines`] las devuelve.
pub fn hide_document(anims: &mut Animations, page: &Page) -> bool {
    anims.hide_timelines(&mut |node, pseudo, timeline| page.source(node, pseudo, timeline).is_some_and(|(source, _)| source == page.root))
}

impl Page<'_> {
    /// Donde esta la linea `timeline` para la animacion de `node`.
    pub fn state(&self, node: NodeId, pseudo: Option<PseudoElement>, timeline: &AnimationTimeline) -> TimelineState {
        match self.source(node, pseudo, timeline) {
            Some((source, axis)) => self.progress(source, axis),
            None => TimelineState::Missing,
        }
    }

    /// La caja que sigue esa linea y en que eje; `None` si no hay linea.
    fn source(&self, node: NodeId, pseudo: Option<PseudoElement>, timeline: &AnimationTimeline) -> Option<(NodeId, TimelineAxis)> {
        match timeline {
            // Con `auto` no hay enlace que medir.
            AnimationTimeline::Auto | AnimationTimeline::None => None,
            AnimationTimeline::Scroll(scroller, axis) => {
                let source = match scroller {
                    Scroller::Root => Some(self.root),
                    // La caja propia; la de un pseudoelemento no se sabe medir y queda inactiva.
                    Scroller::Itself => Some(if pseudo.is_none() { node } else { self.doc.root() }),
                    // El de un pseudoelemento empieza en el elemento que lo genera.
                    Scroller::Nearest if pseudo.is_some() && self.layout.is_scroll_container(node) => Some(node),
                    Scroller::Nearest => self.layout.scroll_container_of(node, self.root),
                };
                // Sin caja que mirar hay linea, pero inactiva: el nodo del documento nunca se desplaza.
                Some((source.unwrap_or_else(|| self.doc.root()), *axis))
            }
            AnimationTimeline::Name(name) => self.named(node, pseudo, &name.0),
        }
    }

    /// El elemento que declara `name`: el propio o el ancestro mas cercano, y su eje.
    fn named(&self, node: NodeId, pseudo: Option<PseudoElement>, name: &str) -> Option<(NodeId, TimelineAxis)> {
        let declared = |st: Option<Rc<ComputedStyle>>| {
            let st = st?;
            let names = &st.animation.scroll_timeline_name;
            // Del mismo nombre repetido vale el ultimo.
            let i = names.iter().rposition(|n| n.0.as_ref().is_some_and(|n| &*n.0 == name))?;
            let axes = &st.animation.scroll_timeline_axis;
            Some(axes.get(i % axes.len().max(1)).copied().unwrap_or(TimelineAxis::Block))
        };
        if let Some(p) = pseudo
            && let Some(axis) = declared(self.styles.pseudo_style(node, p))
        {
            return Some((node, axis));
        }
        let mut at = Some(node);
        while let Some(n) = at {
            if let Some(axis) = declared(self.styles.style(n)) {
                return Some((n, axis));
            }
            at = self.doc.flat_parent(n);
        }
        None
    }

    fn progress(&self, source: NodeId, axis: TimelineAxis) -> TimelineState {
        if !self.layout.is_scroll_container(source) {
            return TimelineState::Inactive;
        }
        let m = self.layout.scroll_metrics(source);
        let vertical = self.styles.style(source).is_some_and(|s| s.is_vertical());
        let across = match axis {
            TimelineAxis::X => true,
            TimelineAxis::Y => false,
            TimelineAxis::Inline => !vertical,
            TimelineAxis::Block => vertical,
        };
        // De derecha a izquierda el desplazamiento va hacia los negativos.
        let (at, range) = match across {
            true if m.min_left < 0.0 => (-m.left, -m.min_left),
            true => (m.left, m.max_left),
            false => (m.top, m.max_top),
        };
        if range < 0.5 { TimelineState::Inactive } else { TimelineState::At((at / range).clamp(0.0, 1.0)) }
    }
}
