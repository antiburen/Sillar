//! Buscar una version nueva, avisar y, en la copia instalada, dejarla descargada y comprobada.
//! Nada se instala.
//!
//! Una consulta anonima al dia del manifiesto firmado (`sillar-update`), con un cliente de red
//! propio que no comparte nada con la navegacion. No se hace ninguna peticion si el programa no
//! lleva claves raiz, si no es una compilacion de publicacion o si esta en modo de prueba, y en
//! Linux nada de esto se compila.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

#[cfg(windows)]
mod download;
#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod net;
#[cfg(all(windows, feature = "ensayo"))]
mod rehearsal;
#[cfg(windows)]
mod service;
#[cfg(not(windows))]
mod system;
#[cfg(all(test, windows))]
mod tests;
#[cfg(all(test, windows))]
mod tests_download;
mod view;

#[cfg(windows)]
pub use service::Updates;
#[cfg(not(windows))]
pub use system::Updates;
pub use view::{Stage, Status, View};

/// Donde se consigue una version nueva. Fija: no sale del manifiesto.
pub const WEB: &str = "https://sillar.dev/";

/// Si este binario es de publicacion: `release.yml` compila con `SILLAR_PUBLICACION=1`, y sin las
/// aserciones de depuracion. Cualquier otro no busca.
pub const PUBLICATION: bool = !cfg!(debug_assertions)
    && match option_env!("SILLAR_PUBLICACION") {
        Some(value) => matches!(value.as_bytes(), b"1"),
        None => false,
    };

#[cfg(feature = "pruebas")]
const _: () = assert!(!PUBLICATION, "lo de las pruebas no entra en una publicacion");
