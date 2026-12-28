//! Lo de una compilacion de ensayo: el manifiesto y el paquete salen de 127.0.0.1, con las raices y la
//! version del sello, y todo se guarda en la carpeta del ensayo.

use crate::engine::{Setup, TIMEOUT, is_installed};
use sillar_rehearsal::stamp;
use sillar_update::{Trust, Version};
use sillar_url::Url;

/// El servidor del ensayo no tiene certificado: lo que el manifiesto dice por HTTPS de 127.0.0.1 se pide
/// por HTTP. De cualquier otro sitio, como siempre.
pub(crate) fn plain(url: &Url) -> Url {
    let text = url.as_str();
    match text.strip_prefix("https://127.0.0.1:").and_then(|rest| Url::parse(&format!("http://127.0.0.1:{rest}")).ok()) {
        Some(local) => local,
        None => url.clone(),
    }
}

impl Setup {
    /// El del programa, en un ensayo. Tambien busca con un guion de pruebas, que es como se conduce.
    pub fn program(_test_mode: bool) -> Setup {
        let stamp = stamp();
        let (major, minor, patch) = sillar_sys::system::windows_version().unwrap_or_default();
        let exe = std::env::current_exe().unwrap_or_default();
        Setup {
            sources: vec![format!("https://127.0.0.1:{}/estable.manifest", stamp.port)],
            trust: Trust { roots: stamp.roots.map(Some), min_epoch: 1 },
            dir: Some(stamp.updates()),
            current: Version::parse(&stamp.version).unwrap_or(Version { major: u32::MAX, minor: 0, patch: 0 }),
            os: Version { major, minor, patch },
            publication: true,
            test_mode: false,
            own_tls13: false,
            timeout: TIMEOUT,
            installed: is_installed(&exe, &stamp.install()),
            metered: Box::new(|| None),
            space: Box::new(|dir| sillar_sys::system::disk_space(dir).ok().map(|s| s.0)),
        }
    }
}
