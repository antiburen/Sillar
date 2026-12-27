//! El sistema de archivos privado de cada origen (`navigator.storage.getDirectory`), del lado del
//! navegador.
//!
//! - [`Engine`]: las operaciones sobre los arboles, sin hilos. Cada particion y origen tiene su
//!   arbol; en disco (perfil normal) o solo en memoria (incognito).
//! - [`Hub`]: el hilo que atiende a los renderers con un motor por perfil.
//!
//! La pagina nombra carpetas y archivos, y esos nombres solo existen dentro del indice: en disco
//! cada archivo lleva un numero nuestro, asi que ningun nombre (`..`, `con`, `a:b`, separadores,
//! puntos finales, mayusculas) llega al sistema de archivos. La particion y el origen los pone el
//! navegador, y los numeros de escritores y manejadores solo valen para quien los abrio.
//!
//! En disco los datos van cifrados por bloques con una clave por archivo (`sealed.rs`), guardada en
//! el indice, que va sellado.
//!
//! `createWritable` escribe en un archivo aparte que sustituye al anterior al cerrarlo, cuando ya
//! esta en disco: un corte deja entero lo de antes o lo de despues. `createSyncAccessHandle`
//! escribe en el sitio, como en Chrome, con un bloqueo exclusivo, sin pisar lo que ya estaba a
//! salvo.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

#[cfg(test)]
mod bench;
mod disk;
mod engine;
mod hub;
mod sealed;
#[cfg(test)]
mod tests;
mod tree;

pub use engine::{Answer, Done, Engine, HANDLE_BIT, Job, Limits, Reply, SiteUsage, UsageSink, is_origin_call};
pub use hub::{Goes, Hub, Wake};
/// De quien es un arbol: la particion (el sitio de la pagina de arriba) y el origen.
pub type OriginKey = (String, String);
pub use sillar_store::Cipher;

/// Quien pide: un documento de una pagina en un renderer. Lo que abren sus workers cuenta como suyo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Client {
    pub host: u32,
    pub page: sillar_protocol::PageId,
    pub doc: sillar_protocol::DocumentId,
}
