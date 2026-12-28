//! El socket del compositor y los archivos que nombra la configuracion del usuario.

use sillar_xkb::Compose;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

/// `O_NONBLOCK`: abrir una tuberia con nombre puesta donde se espera un archivo no deja esperando.
const NONBLOCK: i32 = 0o4000;

/// Los bytes de un archivo regular de como mucho `max`, de los que nombra la configuracion del usuario.
pub fn read_data(path: &str, max: usize) -> Option<Vec<u8>> {
    let file = File::options().read(true).custom_flags(NONBLOCK).open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= max).then_some(bytes)
}

/// La tabla de Compose del usuario o del sistema.
pub fn compose() -> Option<Compose> {
    let variable = |name: &str| std::env::var(name).ok();
    let table = Compose::load(&variable, &mut |path| read_data(path, sillar_xkb::MAX_COMPOSE_FILE));
    table.map_err(|e| eprintln!("sin tabla de Compose ({}): las teclas muertas no escriben", e.what)).ok()
}

/// El socket que dicen `WAYLAND_DISPLAY` (por defecto `wayland-0`) y `XDG_RUNTIME_DIR`, segun `env`.
pub fn wayland_socket(env: impl Fn(&str) -> Option<OsString>) -> io::Result<UnixStream> {
    let missing = |why: String| io::Error::new(io::ErrorKind::Unsupported, format!("sin compositor de Wayland: {why}"));
    let mut path = PathBuf::from(env("WAYLAND_DISPLAY").filter(|v| !v.is_empty()).unwrap_or_else(|| "wayland-0".into()));
    if !path.is_absolute() {
        let dir = env("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_absolute());
        path = dir.ok_or_else(|| missing("no hay XDG_RUNTIME_DIR".into()))?.join(path);
    }
    UnixStream::connect(&path).map_err(|e| missing(e.to_string()))
}
