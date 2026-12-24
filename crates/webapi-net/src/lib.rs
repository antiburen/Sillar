//! Red para scripts: `fetch`, `Request`, `Response`, `Headers`, `XMLHttpRequest` y
//! `navigator.sendBeacon`, y `URLPattern` (en `urlpattern`). Los datos de sus objetos y las peticiones en curso son del nucleo
//! (`rsm_webapi_core::net`); aqui esta lo que hacen.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod cookiestore;
mod fetch;
mod urlpattern;

pub use cookiestore::{cookie_store_scope, cookies_changed};
pub use fetch::*;

use rsm_webapi_core::{areas, bind, blank, classes, csp, cx, data, eventloop, events, exc, forms, limits, modules, net, obj, page, worker};
use rsm_webapi_host::host;
