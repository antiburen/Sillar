//! Broker del navegador: orquestacion de los renderers y de los procesos de medios y de GPU,
//! intermediario de red, marcos, puertos, sockets e IndexedDB del navegador. Ver [`host`].
//!
//! Nunca enlaza el renderer ni el motor de paginas (`prohibido sillar-host` en `pruebas/capas.txt`).
//! `sillar` lo reexporta como `sillar::host`, `sillar::idb` y `sillar::inbox`. [`netlog`]: registro de red
//! de diagnostico del modo de prueba.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

// Modulos de otros crates con sus rutas de siempre (`crate::media`...).
use sillar_cache::hub as cache;
use sillar_coord as coord;
pub use sillar_host_base::inbox;
use sillar_host_base::{hang, wasm_memory, zones};
use sillar_profile::storage;
use sillar_strings as strings;

pub mod abandon;
mod capture_streams;
/// Las extensiones que admite el atributo `accept`, para el filtro del selector.
pub use sillar_files::extensions as accepted_extensions;
mod csp;
mod delivery;
mod devices;
mod drag;
mod files;
pub mod frame_entries;
pub mod frame_forms;
mod frames;
mod fs_access;
pub use fs_access::FsConfig;
pub use sillar_fsaccess::Refusal as FsRefusal;
mod graphics;
pub mod host;
pub mod idb;
mod inherited;
mod joint_history;
pub use inherited::Inherited;
pub use joint_history::{Asked, FrameChange, FrameShown, FrameSource, new_entry_id};
mod keepalive;
mod local_files;
pub use local_files::LocalDoc;
pub use sillar_net::netlog;
mod network;
pub mod page_events;
mod print;
mod reader;
mod requests;
mod service_workers;
mod shared_workers;
pub mod site_data;
mod storage_events;
pub use sillar_nettiming as timing;
mod uploads;
mod windows;
