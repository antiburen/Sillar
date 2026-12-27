//! IndexedDB del lado del navegador.
//!
//! - [`tlv`] (de `sillar-store`): formato de los mensajes y del registro en disco, validado.
//! - [`key`]: claves, rangos y rutas de claves con la comparacion del estandar.
//! - [`engine`]: bases de datos, conexiones, versiones, transacciones con su planificacion,
//!   deshacer y cursores. Lo usa el navegador, que habla con cada documento (o worker) a
//!   traves de [`engine::Client`]; tambien las pruebas de `sillar-webapi`, sin procesos.
//! - [`disk`]: registro de escrituras por origen con compactacion, escritura atomica y
//!   cifrado opcional (el navegador da DPAPI).
//! - [`erase`] (de `sillar-store`): borrados que el sistema no deja hacer, anotados y reintentados.
//!
//! Los valores son bytes del clonado estructurado de `sillar-webapi`: este crate no los entiende,
//! y para los indices y las claves en linea recibe una funcion que evalua rutas de claves
//! sobre ellos ([`engine::Extractor`]). Todo lo que llega del renderer se trata como hostil.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

pub mod disk;
pub mod engine;
pub mod key;

pub use sillar_store::{erase, tlv};

pub use engine::{Backend, Client, Extracted, Extractor, Injector, OriginKey, OtherUsage, Quota};
pub use key::{Key, KeyPath, Range};
pub use tlv::Item;

#[cfg(test)]
mod tests;
