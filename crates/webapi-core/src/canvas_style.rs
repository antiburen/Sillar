//! Defensa contra la huella digital al leer pixeles de un lienzo (2D o WebGL).

use std::hash::{BuildHasher, Hash, Hasher};
use std::sync::OnceLock;

/// Clave de la sesion: aleatoria por proceso (el renderer es uno por sitio), mezclada con el
/// sitio. `RandomState` de `std` da SipHash con claves del sistema.
fn session() -> &'static std::collections::hash_map::RandomState {
    static KEY: OnceLock<std::collections::hash_map::RandomState> = OnceLock::new();
    KEY.get_or_init(std::collections::hash_map::RandomState::new)
}

/// Clave de la perturbacion para un sitio en esta sesion.
pub fn site_key(site: &str) -> u64 {
    let mut h = session().build_hasher();
    "sillar-canvas".hash(&mut h);
    site.hash(&mut h);
    h.finish()
}

#[doc(hidden)] // interno de sillar-webapi
pub use sillar_webapi_host::noise::perturb;
