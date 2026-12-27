//! El `sandbox` de Linux que ven los demas crates: lo de `sandbox_linux.rs` mas lo que hace falta
//! para que compile quien lanza y atiende procesos aislados. No hay aislamiento, asi que no se
//! lanza ninguno y nada se da por aislado.

pub use crate::sandbox_linux::*;

use crate::ipc::{Channel, Limits, Peer, SharedAccess, SharedHandle, SharedMemory};
use crate::process::MemoryUsage;
use std::ffi::OsString;
use std::io;
use std::time::Duration;

fn missing() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "sin aislamiento de procesos en Linux")
}

/// Sin valores: lo que lo contiene no existe.
#[derive(Debug)]
enum Never {}

/// Con `Drop`, como lo que sustituye: soltar a mano uno de estos tipos vale en todos los sistemas.
impl Drop for Never {
    fn drop(&mut self) {
        match *self {}
    }
}

/// Perfil de aislamiento de un proceso de medios.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaProfile {
    Strict,
    Extensions,
}

/// Lo que se pide de un proceso aislado.
#[derive(Clone, Debug)]
pub struct SandboxConfig {
    /// Argumentos tras la ruta del ejecutable.
    pub args: Vec<OsString>,
    /// Variables de entorno adicionales.
    pub env: Vec<(OsString, OsString)>,
    /// Limite de memoria del proceso.
    pub memory_limit: usize,
    /// Limites del canal del lado del padre.
    pub limits: Limits,
    /// La clase de proceso, para diagnostico (en Windows, el nombre de su AppContainer).
    pub app_container: String,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        SandboxConfig::named("Sillar.Renderer")
    }
}

impl SandboxConfig {
    fn named(app_container: &str) -> Self {
        SandboxConfig { args: Vec::new(), env: Vec::new(), memory_limit: 4 << 30, limits: Limits::default(), app_container: app_container.into() }
    }
}

pub fn media_config(profile: MediaProfile) -> SandboxConfig {
    SandboxConfig::named(match profile {
        MediaProfile::Strict => "Sillar.Medios",
        MediaProfile::Extensions => "Sillar.Medios.Extensiones",
    })
}

pub fn capture_config() -> SandboxConfig {
    SandboxConfig::named("Sillar.Captura")
}

pub fn gpu_config() -> SandboxConfig {
    SandboxConfig::named("Sillar.Gpu")
}

pub fn gpu_incognito_config() -> SandboxConfig {
    SandboxConfig::named("Sillar.Gpu.Incognito")
}

/// Hijo aislado. No se puede crear ninguno.
#[derive(Debug)]
pub struct SandboxedProcess {
    never: Never,
}

impl SandboxedProcess {
    pub fn pid(&self) -> u32 {
        match self.never {}
    }

    pub fn main_thread_id(&self) -> u32 {
        match self.never {}
    }

    pub fn wait(&self, _timeout: Option<Duration>) -> io::Result<Option<u32>> {
        match self.never {}
    }

    pub fn kill(&self) -> io::Result<()> {
        match self.never {}
    }

    pub fn memory_usage(&self) -> io::Result<MemoryUsage> {
        match self.never {}
    }

    pub fn set_memory_limit(&self, _bytes: usize) -> io::Result<()> {
        match self.never {}
    }

    pub fn peer(&self) -> Peer<'_> {
        match self.never {}
    }

    pub fn share(&self, _memory: &SharedMemory, _access: SharedAccess) -> io::Result<SharedHandle> {
        match self.never {}
    }

    pub fn cpu_time(&self) -> io::Result<Duration> {
        match self.never {}
    }

    pub fn set_realtime_media(&self) -> io::Result<()> {
        match self.never {}
    }

    pub fn set_background(&self, _background: bool) -> io::Result<()> {
        match self.never {}
    }
}

pub fn launch(_cfg: &SandboxConfig) -> io::Result<(SandboxedProcess, Channel)> {
    Err(missing())
}

/// Ningun proceso lo ha lanzado [`launch`].
pub fn is_sandboxed_child() -> bool {
    false
}

/// No hay canal que heredar.
pub fn child_channel(_limits: Limits) -> io::Result<Channel> {
    Err(missing())
}

/// En Linux un fallo no abre dialogos que callar.
pub fn quiet_errors() {}

pub fn verify_current_media(_profile: MediaProfile) -> io::Result<SandboxStatus> {
    Err(missing())
}

pub fn verify_current_gpu() -> io::Result<SandboxStatus> {
    Err(missing())
}

/// Aqui nunca hubo perfiles de AppContainer.
pub const LEGACY_PROFILES: [&str; 0] = [];

pub fn remove_legacy_profiles() -> io::Result<Vec<(&'static str, io::Error)>> {
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_launched_nor_taken_for_isolated() {
        let kind = |r: io::Result<()>| r.unwrap_err().kind();
        assert_eq!(kind(launch(&SandboxConfig::default()).map(|_| ())), io::ErrorKind::Unsupported);
        assert_eq!(kind(child_channel(Limits::default()).map(|_| ())), io::ErrorKind::Unsupported);
        assert_eq!(kind(verify_current_media(MediaProfile::Strict).map(|_| ())), io::ErrorKind::Unsupported);
        assert_eq!(kind(verify_current_gpu().map(|_| ())), io::ErrorKind::Unsupported);
        assert!(!is_sandboxed_child());
    }
}
