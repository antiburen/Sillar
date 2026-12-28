//! CSSOM para los scripts: `element.style` y `getComputedStyle`, `CSS`, las hojas
//! (`document.styleSheets`, `new CSSStyleSheet()`), sus reglas y `MediaList`.
//!
//! Interno de sillar-webapi: el nucleo lo llama por su enganche (`areas`) y la fachada lo registra.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

pub(crate) use sillar_webapi_core::{bind, classes, cx, domcore, element, exc, node, obj, page, shadow};

pub mod animation;
mod constructed;
mod function_rules;
mod highlights;
mod rules;
mod style;
mod timeline;

use obj::ObjData;
use sillar_dom::NodeId;

#[doc(hidden)] // interno de sillar-webapi
pub use highlights::{HighlightRanges, highlight_work, highlights, install as install_highlights};
#[doc(hidden)] // interno de sillar-webapi
pub use rules::{sheet_of as sheet_id, sheet_owner_mixin, style_sheets};
#[doc(hidden)] // interno de sillar-webapi
pub use style::{get_computed_style, install, register, style_mixin};

/// El id de la hoja construida de este objeto, si lo es (para soltarla con el).
#[doc(hidden)] // interno de sillar-webapi
pub fn constructed_sheet(data: &ObjData) -> Option<u64> {
    data.area::<rules::SheetData>()?.rec.id().filter(|id| id & shadow::CONSTRUCTED != 0)
}

/// Si el objeto de estilo `data` cita un nodo de los que dice `cites`.
#[doc(hidden)] // interno de sillar-webapi
pub fn cites_node(data: &ObjData, cites: &dyn Fn(&NodeId) -> bool) -> bool {
    match data.area::<style::StyleData>() {
        // El nodo del computado de otra ventana es de alli, no de la que lo guarda.
        Some(style::StyleData::Computed { node: n, window: None, .. }) => cites(n),
        _ => false,
    }
}
