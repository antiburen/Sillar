//! Carga y ejecucion de scripts: los `<script>` de la pagina (clasicos, modulos, `document.write`) y
//! los workers, por los dos lados. El estado es del nucleo (`sillar-webapi-core`), que llama aqui por
//! `areas::Scripts` ([`HOOKS`]).
//!
//! Interno de sillar-webapi: los integradores usan la fachada.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

// Modulos del nucleo con sus rutas de siempre (`crate::cx`...).
use sillar_webapi_core::{
    CanvasBackend, WebGlBackend, areas, bind, blank, brands, csp, cx, domcore, element, elements, eventloop, events, exc, extras, inner_text, limits, mutation,
    net, node, obj, page, window_api,
};
use sillar_webapi_host::host;

#[doc(hidden)] // interno de sillar-webapi
pub mod modules;
#[doc(hidden)] // interno de sillar-webapi
pub mod scripts;
#[doc(hidden)] // interno de sillar-webapi
pub mod worker;

/// Lo que el nucleo llama de aqui.
pub const HOOKS: areas::Scripts = areas::Scripts {
    worker_register: worker::register,
    modules_install: modules::install,
    on_connected: scripts::on_connected,
    document_members: scripts::document_members,
    element_members: scripts::script_mixin,
    pump_written: scripts::pump_written,
    run_blocking: scripts::run_blocking,
    try_finish_defer: scripts::try_finish_defer,
    start_worklet_module: modules::start_worklet_module,
    run_worklet_modules: modules::run_worklet_modules,
};
