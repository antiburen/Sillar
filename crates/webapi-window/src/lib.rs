//! Interfaces de `Window`: `Window`, `Location`, `Navigator`, `Screen`, `MediaQueryList`, `Console`,
//! dialogos e impresion. El nucleo (`sillar-webapi-core`) llama aqui por `areas::WindowApi` ([`HOOKS`]).
//!
//! Interno de sillar-webapi: los integradores usan la fachada.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

// Modulos del nucleo con sus rutas de siempre (`crate::cx`...).
use sillar_webapi_core::{areas, bind, blank, cx, data, document, events, exc, frames, geometry, obj, page, range};
use sillar_webapi_host::host;

mod protocol_handlers;
#[doc(hidden)] // interno de sillar-webapi
pub mod window_api;

/// Lo que el nucleo llama de aqui.
pub const HOOKS: areas::WindowApi = areas::WindowApi {
    register: window_api::register,
    finish_realm: window_api::finish_realm,
    release_mqls: window_api::release_mqls,
    hold_mql: window_api::hold_mql,
    print_after_load: window_api::print_after_load,
};
