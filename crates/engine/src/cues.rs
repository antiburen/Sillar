//! Subtitulos sobre el video: donde va cada entrada activa segun sus ajustes (WebVTT, "rendering")
//! y como se pinta, con lo que digan `::cue` y `::cue(...)`. Sin `vertical` (se pinta en
//! horizontal) ni ruby encima del texto.
//!
//! La disposicion y el dibujo estan en `rsm-engine-media`; aqui, los estilos de la pagina.

use crate::paint::Painter;
use rsm_css::ComputedStyle;
use rsm_dom::NodeId;
pub(crate) use rsm_engine_media::cues::Styles;
use rsm_layout::Rect as LRect;
use rsm_webapi::ShownCue;

/// Pinta `cues` sobre la zona `area` (px CSS) que ocupa la imagen del video.
pub(crate) fn paint(p: &mut Painter, video: NodeId, st: &ComputedStyle, area: LRect, cues: &[ShownCue]) {
    let Some(size) = rsm_engine_media::cues::size(area) else { return };
    let (v, doc) = (p.v, p.doc);
    let state = crate::view::state(&v.ui, &v.shared, doc);
    let generation = v.styles.restyle_generation();
    let styled = v
        .shared
        .cue_styles
        .borrow_mut()
        .styled(generation, video, st, size, cues, &mut |target, parent| v.styles.cue_style(doc, &state, video, target, parent));
    rsm_engine_media::cues::paint(p, &v.shared.shaper(), area, cues, styled);
}
