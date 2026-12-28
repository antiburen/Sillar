//! Motor de paginas: une HTML, CSS, layout, texto, imagenes y pintura.
//!
//! [`Page`] recibe los bytes de un documento segun llegan, pide sus recursos a traves de
//! [`host::Host`], atiende la entrada del usuario y entrega una display list de lo visible.
//! No conoce procesos, IPC ni red: todo eso es del anfitrion.
//!
//! - `page`: ciclo de vida del documento, hojas de estilo, recursos y temporizadores.
//! - `view`: estilos, layout y estado de interaccion.
//! - `paint`: de la lista de pintado del layout a la display list, con zonas danadas minimas.
//! - `compose`: presenta lo grabado con cualquier desplazamiento, sin la pagina.
//! - `images`, `fonts`, `svg`: recursos, con sus presupuestos de memoria.
//! - `input`, `forms`, `edit`, `controls`: interaccion y formularios nativos.
//! - `media`, `mediaui`: `<audio>` y `<video>`, y sus controles nativos.
//! - `anim`: transiciones y animaciones CSS.
//! - `dom`, `script`, `scripted`: propiedad del documento, puente con `sillar-webapi` y ciclo de
//!   vida de los scripts.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

// Animaciones con su ruta de siempre (`crate::anim`).
use sillar_anim::anim;
// Edicion de texto con sus rutas de siempre (`crate::forms`...).
use sillar_editing::{edit, forms, moment, selection};
mod access;
pub use sillar_engine_a11y::Memory as AccessibilityMemory;
pub mod autofill;
mod editable;
// Rasterizador del lienzo 2D con su ruta de siempre (`crate::canvas2d`).
use sillar_canvas::canvas2d;
mod clipboard;
pub use sillar_compose as compose;
pub use sillar_view_transition::{Captured, INBOUND_TIMEOUT, MAX_CAPTURE_BYTES};
mod controls;
mod cues;
mod moments;
use sillar_compose::display;
mod dom;
mod focus;
use sillar_webfonts as fonts;
mod form_memory;
mod frames;
mod frameset;
mod hooks;
pub mod host {
    pub use sillar_engine_host::*;
}
// El almacen de imagenes con su ruta de siempre (`crate::images`).
use sillar_pictures as images;
mod input;
pub mod limits;
mod media;
mod mediaui;
mod modify;
mod order;
mod page;
mod paint;
mod perfwatch;
mod picker;
mod pictures;
// Hilos de decodificacion con su ruta de siempre (`crate::pool`).
use sillar_pool as pool;
mod reading_flow;
mod script;
mod scripted;
mod shadow;
mod sight;
mod svg;
mod tab;
mod util;
mod view;

pub use compose::paper::{PrintError, PrintSetup, PrintedPage};
pub use compose::{GlPlace, VideoLayer};
pub use media::MediaUpdate;
pub use order::{AgentOrder, Emitted};
pub use page::{Commit, Page, Popup};
pub use script::response_head;
pub use sillar_css::PageBox;
pub use sillar_drag as drag;
pub use sillar_editing::form_memory::SavedControl;
/// Para bajar la prioridad de los hilos que compilan scripts (vease `sillar_js`).
pub use sillar_js::{Cutoff, set_compile_thread_init, set_thread_stack_budget};
