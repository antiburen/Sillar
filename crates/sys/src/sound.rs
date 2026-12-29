//! El socket del servidor de sonido (PulseAudio o `pipewire-pulse`). Por el se puede grabar el
//! microfono: solo lo abre el navegador, que habla con el con `sillar-pulse` (solo reproduccion).
//! Un proceso aislado no puede: no tiene archivos ni puede crear sockets.

use std::ffi::OsString;
use std::io::{self, Read};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

/// Bytes de la galleta de autenticacion.
const COOKIE_LEN: u64 = 256;
/// Plazo de una escritura: un servidor que no lee se da por perdido.
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

fn path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// El socket que dice el entorno: `PULSE_SERVER` (solo rutas de este equipo), `PULSE_RUNTIME_PATH`
/// o `XDG_RUNTIME_DIR/pulse/native`.
fn socket_of(server: Option<OsString>, runtime: Option<PathBuf>, xdg: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(server) = server.filter(|s| !s.is_empty()) {
        // Una lista; `{maquina}` delante de cada uno dice para que equipo vale.
        let text = server.to_str()?;
        let found = text.split_ascii_whitespace().find_map(|s| {
            let s = s.rsplit('}').next()?;
            let s = s.strip_prefix("unix:").unwrap_or(s);
            s.starts_with('/').then(|| PathBuf::from(s))
        });
        return found;
    }
    runtime.or_else(|| Some(xdg?.join("pulse"))).map(|dir| dir.join("native"))
}

/// Donde esta el socket, si hay uno. No espera a nadie. Sin pantalla (`set_headless`) no lo hay.
pub fn server() -> Option<PathBuf> {
    if sillar_desktop::window::headless() {
        return None;
    }
    socket_of(std::env::var_os("PULSE_SERVER"), path("PULSE_RUNTIME_PATH"), path("XDG_RUNTIME_DIR")).filter(|p| p.exists())
}

/// Conecta. Puede tardar si el servidor no atiende: no se llama desde el hilo de la ventana. Las
/// escrituras tienen plazo; las lecturas esperan.
pub fn connect() -> io::Result<UnixStream> {
    let path = server().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no hay servidor de sonido"))?;
    let stream = UnixStream::connect(path)?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    Ok(stream)
}

/// La galleta de autenticacion del usuario (vacia si no la tiene: en el mismo equipo al servidor le
/// basta con saber quien es).
pub fn cookie() -> Vec<u8> {
    let home = path("HOME");
    let config = path("XDG_CONFIG_HOME").or_else(|| home.as_ref().map(|h| h.join(".config")));
    let files = [path("PULSE_COOKIE"), config.map(|c| c.join("pulse/cookie")), home.map(|h| h.join(".pulse-cookie"))];
    for file in files.into_iter().flatten() {
        let mut cookie = Vec::new();
        if std::fs::File::open(file).and_then(|f| f.take(COOKIE_LEN).read_to_end(&mut cookie)).is_ok() {
            return cookie;
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_socket_comes_from_the_environment() {
        let dir = |s: &str| Some(PathBuf::from(s));
        let env = |s: &str| Some(OsString::from(s));
        assert_eq!(socket_of(None, None, dir("/run/u")), dir("/run/u/pulse/native"));
        assert_eq!(socket_of(None, dir("/run/p"), dir("/run/u")), dir("/run/p/native"));
        assert_eq!(socket_of(env(""), None, None), None);
        assert_eq!(socket_of(env("unix:/a/b"), None, dir("/run/u")), dir("/a/b"));
        assert_eq!(socket_of(env("{otra}tcp:equipo:4713 {esta}/c"), None, None), dir("/c"));
        // Por la red no se conecta, ni se cae a la de este equipo.
        assert_eq!(socket_of(env("tcp:equipo"), None, dir("/run/u")), None);
    }
}
