//! Actualizaciones firmadas: el formato del manifiesto, su analizador estricto y la verificacion; y,
//! del cliente, el calendario, el estado que guarda y lo que ofrece. Sin red, sin disco, sin reloj y
//! sin azar: todo llega como parametro.
//!
//! Dos niveles de clave: las raices, cuyas publicas van en el programa ([`TRUST`]), solo autorizan
//! una clave de publicacion con un numero de epoca; la de publicacion firma cada manifiesto. El
//! manifiesto es texto de lineas:
//!
//! ```text
//! sillar-firmado 1
//! autorizacion <A|B> <epoca> <clave-publica-hex> <firma-raiz-hex>
//! firma ed25519 <firma-hex>
//! ---
//! producto sillar
//! canal estable
//! ...
//! ```
//!
//! La raiz firma `"sillar-autorizacion-v1\0"`, la epoca (u32, el byte mayor primero) y los 32
//! bytes de la clave; la de publicacion, `"sillar-manifiesto-v1\0"`, la epoca y el cuerpo byte a
//! byte. Admite mas lineas `firma` de otros algoritmos, que hoy se saltan.
#![doc(test(attr(forbid(unsafe_code))))]
#![forbid(unsafe_code)]

mod check;
mod download;
mod manifest;
mod schedule;
mod signed;
mod state;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_client;
mod version;

pub use check::{Offer, first_valid, offer, record, stale};
pub use download::{BAD_PER_DAY, MAX_RECORD, Record, Wanted, is_rest, keeps, space_needed, strong_etag, wanted};
pub use manifest::{Artifact, MAX_ARTIFACT, MAX_ROLLOUT_HOURS, MAX_VALIDITY, Manifest};
pub use schedule::{DAY, RETRY, STALE_AFTER, START_DELAY, automatic, next_check, start_delay};
pub use signed::{Authorization, Root, Seen, TRUST, Trust, Verified, sign_manifest, verify};
/// El resumen de los artefactos, a trozos.
pub use sillar_crypto::prim::Sha256;
pub use state::{Latest, MAX_STATE, State, Stored, is_newer};
pub use version::{CURRENT, Version};

/// El producto de estos manifiestos.
pub const PRODUCT: &str = "sillar";
/// El unico canal por ahora.
pub const STABLE: &str = "estable";
/// La plataforma de la version de Windows.
pub const WINDOWS_X64: &str = "windows-x64";
/// El manifiesto firmado no pasa de esto.
pub const MAX_SIGNED: usize = 16 * 1024;

/// Por que no vale un manifiesto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    TooLarge,
    /// No tiene la forma que debe; dice que.
    Malformed(&'static str),
    /// La raiz que lo autoriza no esta definida en este programa.
    NoRoot,
    BadSignature,
    /// Epoca anterior a la minima o a la ya vista.
    OldEpoch,
    /// Serie anterior a la ya vista, o la misma con otro contenido.
    OldSerial,
    Expired,
    Product,
    Channel,
    /// No trae nada para esta plataforma.
    Platform,
    /// El cifrado ha fallado.
    Crypto,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Error::TooLarge => "the manifest is too large",
            Error::Malformed(what) => return write!(f, "malformed manifest: {what}"),
            Error::NoRoot => "the root key is not defined in this build",
            Error::BadSignature => "bad signature",
            Error::OldEpoch => "old key epoch",
            Error::OldSerial => "old serial number",
            Error::Expired => "the manifest has expired",
            Error::Product => "another product",
            Error::Channel => "another channel",
            Error::Platform => "nothing for this platform",
            Error::Crypto => "the cryptography failed",
        };
        f.write_str(text)
    }
}

/// Si ya le toca a quien saco `draw` (0 a 99, al azar, uno por version): las tandas se abren solas
/// a lo largo de `rollout_hours` desde que se publico.
pub fn due(manifest: &Manifest, draw: u8, now: u64) -> bool {
    due_at(manifest.published, manifest.rollout_hours, draw, now)
}

/// [`due`] con los dos datos del manifiesto que se guardan.
fn due_at(published: u64, rollout_hours: u32, draw: u8, now: u64) -> bool {
    let wait = u64::from(rollout_hours) * 3600 * u64::from(draw.min(99)) / 100;
    now >= published.saturating_add(wait)
}
