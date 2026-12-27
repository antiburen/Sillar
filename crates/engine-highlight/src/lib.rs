//! `::highlight()`: lo que pintan los resaltados registrados en `CSS.highlights`. No toca el estilo
//! ni el layout: sus estilos se calculan al pintar y solo si hay algo registrado.
//!
//! Interno de sillar-engine: su pintor lo llama.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use sillar_css::values::{TextDecorationLine, TextDecorationStyle};
use sillar_css::{AbsColor, ElementState, StyleEngine};
use sillar_dom::{Document, NodeId};
use sillar_editing::point::Point;
use sillar_editing::selection::Selection;
use sillar_gfx::Color;
use sillar_layout::{Layout, Rect};
use sillar_webapi_cssom::HighlightRanges;
use std::collections::HashMap;

/// Elementos para los que se calcula estilo en un repintado, como mucho.
const MAX_STYLED: usize = 20_000;

/// Subrayado, linea por encima o tachado de un resaltado.
#[derive(Clone, Copy)]
pub struct Line {
    pub lines: TextDecorationLine,
    pub style: TextDecorationStyle,
    pub color: Color,
}

/// Lo que un resaltado cambia en las letras de un rectangulo (px CSS).
#[derive(Clone, Copy)]
pub struct Ink {
    pub rect: Rect,
    pub color: Option<Color>,
    pub line: Option<Line>,
}

/// Los fondos de cada nodo de texto, de abajo arriba.
pub type Backgrounds = HashMap<NodeId, Vec<(Rect, Color)>>;

/// Los cambios en las letras de cada nodo de texto, de abajo arriba.
pub type Inks = HashMap<NodeId, Vec<Ink>>;

/// Lo que un resaltado pone en el texto de un elemento, con lo heredado.
#[derive(Clone, Copy, Default)]
struct Look {
    background: Option<Color>,
    color: Option<Color>,
    line: Option<Line>,
}

/// Lo registrado en `CSS.highlights` de los documentos en blanco de dentro de uno, cada lista con
/// los elementos de marco que llevan a su documento.
pub type Frames = Vec<(Vec<NodeId>, Vec<HighlightRanges>)>;

/// De `frames`, lo del documento del marco `n` y lo de los documentos de dentro de el.
pub fn under(frames: &Frames, n: NodeId) -> (Vec<HighlightRanges>, Frames) {
    let (mut own, mut deeper) = (Vec::new(), Vec::new());
    for (path, list) in frames {
        match path.split_first() {
            Some((&first, rest)) if first == n && rest.is_empty() => own.clone_from(list),
            Some((&first, rest)) if first == n => deeper.push((rest.to_vec(), list.clone())),
            _ => {}
        }
    }
    (own, deeper)
}

/// Anade a `backgrounds` y a `inks` lo de `highlights`, en su orden. No hace nada si no hay ninguno.
pub fn gather(
    highlights: &[HighlightRanges],
    styles: &StyleEngine,
    layout: &Layout,
    state: &dyn ElementState,
    doc: &Document,
    backgrounds: &mut Backgrounds,
    inks: &mut Inks,
) {
    let mut left = MAX_STYLED;
    for h in highlights {
        let mut looks: HashMap<NodeId, Look> = HashMap::new();
        // Como en el resto de pseudoelementos de resaltado, cada propiedad se hereda del de los
        // antepasados.
        let mut look = |element: NodeId| {
            let mut chain = Vec::new();
            let mut base = Look::default();
            let mut at = Some(element);
            while let Some(e) = at.filter(|&e| doc.element(e).is_some()) {
                if let Some(known) = looks.get(&e) {
                    base = *known;
                    break;
                }
                chain.push(e);
                at = doc.get(e).and_then(|n| n.parent());
            }
            for e in chain.into_iter().rev() {
                if left > 0
                    && let Some(own) = styles.highlight_style(doc, state, e, &h.name)
                {
                    let st = &own.style;
                    if own.background {
                        base.background = Some(color(st.resolve_color(&st.background.background_color))).filter(|c| c.a > 0);
                    }
                    if own.color {
                        base.color = Some(color(st.resolve_color(&st.text.color)));
                    }
                    if own.decoration {
                        let lines = st.misc.text_decoration_line;
                        let any = lines.underline || lines.overline || lines.line_through;
                        let ink = color(st.resolve_color(&st.misc.text_decoration_color));
                        base.line = any.then_some(Line { lines, style: st.misc.text_decoration_style, color: ink });
                    }
                }
                left = left.saturating_sub(1);
                looks.insert(e, base);
            }
            base
        };
        for &((a, from), (b, to)) in &h.ranges {
            let range = Selection { anchor: Point::new(a, from), focus: Point::new(b, to) };
            for (n, r) in range.ranges(doc) {
                let Some(parent) = doc.get(n).and_then(|x| x.parent()) else { continue };
                let here = look(parent);
                if here.background.is_none() && here.color.is_none() && here.line.is_none() {
                    continue;
                }
                for rect in layout.range_rects(n, r) {
                    if let Some(c) = here.background {
                        backgrounds.entry(n).or_default().push((rect, c));
                    }
                    if here.color.is_some() || here.line.is_some() {
                        inks.entry(n).or_default().push(Ink { rect, color: here.color, line: here.line });
                    }
                }
            }
        }
    }
}

fn color(c: AbsColor) -> Color {
    let [r, g, b, a] = c.to_rgba8();
    Color::rgba(r, g, b, a)
}
