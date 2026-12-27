//! Selectores CSS de nivel 4 (analisis, especificidad, serializacion) y su coincidencia con
//! elementos del DOM.
//!
//! Interno de sillar-css: los integradores usan la fachada `sillar-css`, que reexporta lo publico.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

// Modulos de sillar-css-syntax con sus rutas de siempre (`crate::limits`...).
use sillar_css_syntax::{limits, parser, token, util};

#[doc(hidden)]
pub mod matching;
#[doc(hidden)]
pub mod selector;
pub mod transition;
