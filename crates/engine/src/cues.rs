//! Subtitulos sobre el video: donde va cada entrada activa segun sus ajustes (WebVTT, "rendering")
//! y como se pinta, con lo que digan `::cue` y `::cue(...)`. Sin `vertical` (se pinta en
//! horizontal) ni ruby encima del texto.
//!
//! La disposicion y el dibujo estan en `sillar-engine-media`; aqui, los estilos de la pagina.

use crate::paint::Painter;
use sillar_css::ComputedStyle;
use sillar_dom::NodeId;
pub(crate) use sillar_engine_media::cues::Styles;
use sillar_layout::Rect as LRect;
use sillar_webapi::ShownCue;

/// Pinta `cues` sobre la zona `area` (px CSS) que ocupa la imagen del video.
pub(crate) fn paint(p: &mut Painter, video: NodeId, st: &ComputedStyle, area: LRect, cues: &[ShownCue]) {
    let Some(size) = sillar_engine_media::cues::size(area) else { return };
    let (v, doc) = (p.v, p.doc);
    let state = crate::view::state(&v.ui, &v.shared, doc);
    let generation = v.styles.restyle_generation();
    let styled = v
        .shared
        .cue_styles
        .borrow_mut()
        .styled(generation, video, st, size, cues, &mut |target, parent| v.styles.cue_style(doc, &state, video, target, parent));
    sillar_engine_media::cues::paint(p, &v.shared.shaper(), area, cues, styled);
}
