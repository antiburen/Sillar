//! Arrastrar y soltar de HTML: lo que no necesita motor ni procesos. El motor pone los elementos
//! y los sucesos ([`target`], [`source`]) y el navegador lleva la sesion entre documentos
//! ([`session`]).

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

pub mod edge;
pub mod effect;
pub mod page;
pub mod session;
pub mod source;
pub mod target;

pub use effect::{Allowed, Effect, Mods};
pub use page::Tell;

/// Lo que se mueve el raton, en px CSS, antes de que una pulsacion sea un arrastre (Chrome).
pub const THRESHOLD: f32 = 4.0;
/// Elementos como mucho de un arrastre, bytes de cada tipo y de todos los datos juntos.
pub const MAX_ITEMS: usize = 64;
pub const MAX_TYPE: usize = 256;
pub const MAX_BYTES: usize = 4 << 20;

/// Lo que lleva un arrastre.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    /// (tipo, datos). Antes de soltar, quien esta debajo solo ve los tipos.
    pub items: Vec<(String, String)>,
    pub allowed: Allowed,
    /// Sale de texto que se puede editar: soltarlo lo mueve, salvo que se pida copiar.
    pub movable: bool,
}

impl Offer {
    /// Dentro de los topes: lo que no cabe se queda fuera.
    pub fn bounded(mut self) -> Offer {
        let mut left = MAX_BYTES;
        self.items.retain(|(kind, data)| {
            let fits = kind.len() <= MAX_TYPE && data.len() <= left;
            left -= if fits { data.len() } else { 0 };
            fits
        });
        self.items.truncate(MAX_ITEMS);
        self
    }

    /// Los tipos, sin datos.
    pub fn kinds(&self) -> Vec<(String, String)> {
        self.items.iter().map(|(kind, _)| (kind.clone(), String::new())).collect()
    }

    pub fn has_text(&self) -> bool {
        self.items.iter().any(|(kind, _)| kind == "text/plain")
    }
}

/// Quien lleva el arrastre ante el sistema. Sin proveedor no hay arrastre.
pub trait Provider: Send + Sync + std::fmt::Debug {
    /// Empieza un arrastre con estos tipos; `false`, el sistema no lo admite.
    fn start(&self, offer: &Offer) -> bool;
}

/// El proveedor de las pruebas: el arrastre lo mueve el raton que se inyecta y no sale a Windows.
#[cfg(any(test, feature = "pruebas"))]
#[derive(Debug, Default)]
pub struct Fake;

#[cfg(any(test, feature = "pruebas"))]
impl Provider for Fake {
    fn start(&self, _: &Offer) -> bool {
        true
    }
}

#[cfg(test)]
mod tests;
