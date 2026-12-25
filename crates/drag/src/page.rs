//! El lado de la pagina: lo que se guarda mientras se arrastra, lo que lleva lo arrastrado antes de
//! que la pagina diga nada y adonde va el texto que se mueve.

use crate::source::Kind;
use crate::target::Target;
use crate::{Mods, Offer, THRESHOLD};
use std::ops::Range;

/// Lo que se le dice a la pagina durante un arrastre. Las coordenadas, en px del dispositivo.
#[derive(Debug)]
pub enum Tell {
    /// `source`: el arrastre salio de esta pagina (`drag`). `over`: esta bajo el raton.
    Step {
        x: i32,
        y: i32,
        mods: Mods,
        source: bool,
        over: bool,
        offer: Offer,
    },
    Leave,
    Drop {
        x: i32,
        y: i32,
        mods: Mods,
        offer: Offer,
    },
    /// Se acabo el que salio de esta pagina.
    End {
        x: i32,
        y: i32,
        mods: Mods,
        effect: crate::Effect,
    },
}

/// El estado de una pagina. `S` es un elemento y `K` lo que se quita del origen si se mueve.
#[derive(Debug)]
pub struct State<S, K> {
    /// El navegador admite arrastrar.
    pub enabled: bool,
    /// Pulsacion que se hace arrastre si el raton se mueve: que, y donde fue.
    armed: Option<(S, Kind, (f32, f32))>,
    /// El arrastre que salio de esta pagina.
    pub source: Option<(S, K, Offer)>,
    pub target: Target<S>,
    /// Donde esta el raton en la pagina, en px CSS.
    pub at: (f32, f32),
}

impl<S, K> Default for State<S, K> {
    fn default() -> State<S, K> {
        State { enabled: false, armed: None, source: None, target: Target::default(), at: (0.0, 0.0) }
    }
}

impl<S: Clone + PartialEq, K> State<S, K> {
    /// El boton se pulsa: `enabled`, si el navegador admite arrastrar.
    pub fn pressed(&mut self, enabled: bool) {
        (self.enabled, self.armed) = (enabled, None);
    }

    pub fn arm(&mut self, spot: S, kind: Kind) {
        self.armed = Some((spot, kind, self.at));
    }

    /// El raton se movio con el boton (`left`): lo que empieza a arrastrarse.
    pub fn moved(&mut self, left: bool) -> Option<(S, Kind)> {
        let (_, _, from) = self.armed.as_ref()?;
        let far = (self.at.0 - from.0).abs() >= THRESHOLD || (self.at.1 - from.1).abs() >= THRESHOLD;
        if !left {
            self.armed = None;
        }
        self.armed.take_if(|_| far).map(|(spot, kind, _)| (spot, kind))
    }

    /// El boton se suelta sin haber arrastrado.
    pub fn released(&mut self) -> Option<(S, Kind)> {
        self.armed.take().map(|(spot, kind, _)| (spot, kind))
    }
}

/// Los datos con los que empieza un arrastre: `url`, la del enlace o la imagen; `image`, la de la
/// imagen; `text` y `html`, lo seleccionado.
pub fn items(kind: Kind, url: Option<&str>, image: Option<&str>, text: Option<String>, html: Option<String>) -> Vec<(String, String)> {
    let mut items = Vec::new();
    let mut add = |kind: &str, data: String| items.push((kind.to_string(), data));
    match kind {
        Kind::Element => {}
        Kind::Link | Kind::Image => {
            if let Some(url) = url {
                add("text/uri-list", url.to_string());
                add("text/plain", url.to_string());
            }
            if let Some(image) = image {
                let src = image.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;");
                add("text/html", format!("<img src=\"{src}\">"));
            }
        }
        Kind::Selection => {
            if let Some(text) = text {
                add("text/plain", text);
            }
            if let Some(html) = html {
                add("text/html", html);
            }
        }
    }
    items
}

/// Donde queda el punto `at` de un campo al quitar `range`; `None` si esta en lo que se quita.
pub fn without(at: usize, range: &Range<usize>) -> Option<usize> {
    (at < range.start || at > range.end).then(|| if at > range.end { at - range.len() } else { at })
}

/// Lo mismo para una posicion del nodo de texto en el que acaba lo que se quita (`end`); `start`,
/// si tambien empezaba en el.
pub fn offset_without(offset: u32, start: Option<u32>, end: u32) -> u32 {
    if offset >= end { offset - end + start.unwrap_or(0) } else { offset }
}
