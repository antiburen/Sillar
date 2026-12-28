//! Valores de CSS: numeros y `calc()`, colores, valores de cada propiedad, tabla de propiedades,
//! abreviaturas, declaraciones, propiedades personalizadas y consultas de medios.
//!
//! Interno de sillar-css: los integradores usan la fachada `sillar-css`, que reexporta lo publico.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

// Modulos de sillar-css-syntax con sus rutas de siempre (`crate::parser`...).
use sillar_css_syntax::{limits, parser, token, util};

pub mod anchor;
#[doc(hidden)]
pub mod calc;
mod calc_size;
#[doc(hidden)]
pub mod color;
#[doc(hidden)]
pub mod computed;
#[doc(hidden)]
pub mod context;
mod corner;
#[doc(hidden)]
pub mod custom;
#[doc(hidden)]
pub mod declaration;
#[doc(hidden)]
pub mod device;
mod font_adjust;
mod font_variant;
mod interpolate;
mod matrix;
pub mod position_try;

mod gap_rules;
#[doc(hidden)]
pub mod media;
pub mod motion;
mod named_colors;
mod names;
#[doc(hidden)]
pub mod properties;
#[doc(hidden)]
pub mod registered;
pub mod shape;
mod shape_outside;
#[doc(hidden)]
pub mod shorthand;
mod text_box;
mod timeline;
pub mod values;
mod written;
pub use corner::CornerShape;
mod zoom;
