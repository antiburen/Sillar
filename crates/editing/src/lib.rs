//! Edicion de texto del motor: el editor de un campo (`edit`), su disposicion en lineas
//! (`fieldtext`), el estado y el envio de los formularios (`forms`) y la seleccion, la busqueda y la
//! copia (`selection`). No conoce JavaScript ni la red.
//!
//! Interno del motor: `sillar-engine` lo usa con sus rutas de siempre (`crate::forms`...) y reexporta sus
//! limites en `sillar_engine::limits`.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

#[doc(hidden)]
pub mod caret;
#[doc(hidden)]
pub mod edit;
#[doc(hidden)] // interno de sillar-engine
pub mod editable;
#[doc(hidden)]
pub mod fieldtext;
#[doc(hidden)]
pub mod form_memory;
#[doc(hidden)]
pub mod forms;
#[doc(hidden)] // interno de sillar-engine
pub mod ime;
pub mod limits;
#[doc(hidden)] // interno de sillar-engine
pub mod listbox;
#[doc(hidden)]
mod listpick;
#[doc(hidden)]
pub mod moment;
#[doc(hidden)]
pub mod picker;
#[doc(hidden)]
pub mod point;
#[doc(hidden)]
pub mod selection;
#[doc(hidden)] // interno de sillar-engine
pub mod suggest;
#[doc(hidden)]
pub mod util;
