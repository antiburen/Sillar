//! `<audio>` y `<video>` sin el documento del motor: el estado de cada elemento y su
//! reproductor ([`media`]), las salidas de audio ([`webaudio`]), y la disposicion y el dibujo de
//! los controles nativos ([`mediaui`]) y de los subtitulos ([`cues`]). El motor pone lo que
//! necesita la pagina: scripts, anfitrion, layout y estilos.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

pub mod cues;
mod host;
pub mod media;
pub mod mediaui;
pub mod webaudio;

pub use host::{MediaCors, MediaPanel, PictureInPictureAsk};
pub use media::MediaUpdate;

use sillar_compose::display::Recorder;
use sillar_css::ComputedStyle;
use sillar_gfx::{Color, Rect};
use sillar_layout::Rect as LRect;
use sillar_text::ShapedRun;

/// Donde se dibujan los controles y los subtitulos: lo que se pide de la pintura de la pagina.
pub trait Canvas {
    fn recorder(&mut self) -> &mut Recorder;
    /// Pixeles fisicos por px CSS.
    fn scale(&self) -> f32;
    /// La caja `r` (px CSS) en pixeles, ajustada a ellos.
    fn snap(&self, r: LRect) -> Rect;
    /// Escribe `text` con la letra de `st` desde `(x, baseline)`, en px CSS.
    fn label(&mut self, st: &ComputedStyle, text: &str, x: f32, baseline: f32, color: Color);
    /// Dibuja una tirada ya compuesta desde `(x, baseline)`, en px CSS.
    fn glyphs(&mut self, run: &ShapedRun, x: f32, baseline: f32, color: Color);
}

mod util {
    pub use sillar_editing::util::trim;

    pub fn color(c: sillar_css::AbsColor) -> sillar_gfx::Color {
        let [r, g, b, a] = c.to_rgba8();
        sillar_gfx::Color::rgba(r, g, b, a)
    }
}

/// Los tipos de la web API, con el nombre corto de siempre.
mod w {
    pub use sillar_webapi_host::capture;
    pub use sillar_webapi_host::host::*;
    pub use sillar_webapi_media::texttracks::{ShownCue, TrackChoice};
}
