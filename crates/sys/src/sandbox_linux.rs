//! Aislamiento en Linux: relanza el propio ejecutable en sus espacios de nombres, con una raiz
//! vacia, sin capacidades, con Landlock y con un filtro de llamadas (`sillar-sys-jail`). El hijo se
//! aisla solo, antes de `main`, y [`launch`] no vuelve hasta haberlo visto desde fuera.
//!
//! Falla cerrado: sin una de las capas no hay hijo y el error dice cual. No hay modo reducido.
//!
//! El tope de memoria del nucleo (`RLIMIT_DATA`) cuenta lo que se puede escribir, no lo que se usa, y
//! lleva el margen de las pilas. Ademas, un hilo vigila lo que cada hijo tiene de verdad en memoria y
//! mata al que pasa de su tope (ver `sandbox_watch`).

use crate::ipc::{Channel, ChildPeer, Limits, Peer, SharedAccess, SharedHandle, SharedMemory};
use crate::process::{self, BorrowedProcess, MemoryUsage};
use crate::sandbox_watch as watch;
use sillar_sys_jail as jail;
use std::ffi::OsString;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub use jail::{SIGNALED, Status as SandboxStatus};

/// La biblioteca de C llama a lo de `.init_array` antes de `main`, cuando solo hay un hilo. Sin la
/// marca de [`launch`] no hace nada. Las funciones de este modulo lo nombran para que todo binario
/// que las use lo lleve.
// SAFETY: la seccion es una tabla de punteros a funciones sin argumentos que la biblioteca de C
// recorre una vez (los que pasa glibc se ignoran); `enter` no deja escapar un panico.
#[used]
#[unsafe(link_section = ".init_array")]
static ENTRY: extern "C" fn() = {
    extern "C" fn enter() {
        jail::enter_if_marked();
    }
    enter
};

fn linked() {
    std::hint::black_box(&ENTRY);
}

/// Configuracion del proceso aislado.
#[derive(Clone, Debug)]
pub struct SandboxConfig {
    /// Argumentos tras la ruta del ejecutable.
    pub args: Vec<OsString>,
    /// El entorno del hijo: solo recibe esto y la marca.
    pub env: Vec<(OsString, OsString)>,
    /// Limite de memoria comprometida, sin contar las pilas de los hilos.
    pub memory_limit: usize,
    /// Limites del canal del lado del padre.
    pub limits: Limits,
    /// La clase de proceso, para diagnostico (en Windows, el nombre de su AppContainer). Todas se
    /// aislan igual.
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

/// Perfil de un proceso de medios. En Linux los codecs son los propios: los dos se aislan igual que
/// el renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaProfile {
    Strict,
    Extensions,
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

/// El de un proceso de GPU, que en Linux no hay: el que se lance no pasa [`verify_current_gpu`].
pub fn gpu_config() -> SandboxConfig {
    SandboxConfig::named("Sillar.Gpu")
}

pub fn gpu_incognito_config() -> SandboxConfig {
    SandboxConfig::named("Sillar.Gpu.Incognito")
}

/// Aqui nunca hubo perfiles de AppContainer.
pub const LEGACY_PROFILES: [&str; 0] = [];

pub fn remove_legacy_profiles() -> io::Result<Vec<(&'static str, io::Error)>> {
    Ok(Vec::new())
}

/// Hijo aislado. Al soltarlo se le mata y se le recoge.
#[derive(Debug)]
pub struct SandboxedProcess {
    watched: Arc<watch::Watched>,
    peer: ChildPeer,
}

impl Drop for SandboxedProcess {
    fn drop(&mut self) {
        // Aqui y no al soltar `child`: el vigilante o quien lo comprueba pueden tenerlo cogido.
        let _ = self.watched.child.kill();
        let _ = self.watched.child.wait(None);
    }
}

impl SandboxedProcess {
    /// Su PID visto desde aqui (dentro, el hijo es el 1 y no debe mandarlo).
    pub fn pid(&self) -> u32 {
        self.watched.child.pid()
    }

    /// El numero de su hilo principal, que en Linux es el del proceso.
    pub fn main_thread_id(&self) -> u32 {
        self.watched.child.pid()
    }

    /// Espera a que termine. `None` si sigue vivo al agotar `timeout`. Un hijo muerto por una senal
    /// da [`SIGNALED`] mas su numero: una caida (`SIGSEGV`, tambien la de `abort`, o `SIGSYS`, la de
    /// una llamada de fuera de la lista) nunca parece una salida.
    pub fn wait(&self, timeout: Option<Duration>) -> io::Result<Option<u32>> {
        self.watched.child.wait(timeout)
    }

    pub fn kill(&self) -> io::Result<()> {
        self.watched.child.kill()
    }

    fn borrowed(&self) -> BorrowedProcess<'_> {
        process::of_child(self.watched.child.pid(), self.watched.child.pidfd())
    }

    pub fn memory_usage(&self) -> io::Result<MemoryUsage> {
        process::memory_usage(self.borrowed())
    }

    /// Cambia el limite de memoria comprometida ([`SandboxConfig::memory_limit`]).
    pub fn set_memory_limit(&self, bytes: usize) -> io::Result<()> {
        self.watched.child.set_memory_limit(bytes as u64)?;
        self.watched.set_limit(bytes as u64);
        Ok(())
    }

    /// Este proceso, para compartir regiones con el: viajan por el canal que dio [`launch`].
    pub fn peer(&self) -> Peer<'_> {
        self.peer.peer()
    }

    /// Comparte `memory` con este proceso; el valor devuelto es valido en el.
    pub fn share(&self, memory: &SharedMemory, access: SharedAccess) -> io::Result<SharedHandle> {
        memory.share_with(self.peer(), access)
    }

    /// Tiempo de CPU que lleva gastado el proceso, con todos sus hilos.
    pub fn cpu_time(&self) -> io::Result<Duration> {
        process::cpu_time(self.borrowed())
    }

    pub fn set_realtime_media(&self) -> io::Result<()> {
        process::set_realtime_media(self.borrowed())
    }

    pub fn set_background(&self, background: bool) -> io::Result<()> {
        process::set_background(self.borrowed(), background)
    }
}

/// Lanza el propio ejecutable aislado y da su canal. Todos salen de un mismo hilo lanzador, asi que
/// viven aunque acabe el que llama y mueren con el proceso. Vuelve cuando el hijo se ha aislado y se
/// ha comprobado; quien no pueda esperar usa [`launch_without_waiting`].
pub fn launch(cfg: &SandboxConfig) -> io::Result<(SandboxedProcess, Channel)> {
    start(cfg, jail::launch)
}

/// Como [`launch`], sin esperar al hijo: un hilo aparte lo comprueba y, si no se aisla o no lo dice
/// a tiempo, lo mata. Hasta que pasa no corre nada suyo, y lo que se le mande queda en el canal.
pub fn launch_without_waiting(cfg: &SandboxConfig) -> io::Result<(SandboxedProcess, Channel)> {
    start(cfg, jail::launch_detached)
}

fn start(cfg: &SandboxConfig, launch: fn(jail::Spawn) -> io::Result<Arc<jail::Child>>) -> io::Result<(SandboxedProcess, Channel)> {
    linked();
    let (channel, theirs, peer) = Channel::for_sandbox(cfg.limits)?;
    let memory_limit = cfg.memory_limit as u64;
    // La base de zonas y el nombre de la de ahora, salvo que quien llama ponga otra.
    let (zones, tz) = crate::time::for_child()?;
    let mut env = cfg.env.clone();
    if let Some(tz) = tz.filter(|_| !env.iter().any(|(name, _)| name == "TZ")) {
        env.push(("TZ".into(), tz));
    }
    let child = launch(jail::Spawn { args: cfg.args.clone(), env, memory_limit, channel: theirs, zones })?;
    let watched = watch::add(child, memory_limit)?;
    Ok((SandboxedProcess { watched, peer }, channel))
}

/// Por que el sistema no deja aislar un proceso.
#[derive(Debug, Clone)]
pub struct Refusal {
    /// Falta el perfil de AppArmor del ejecutable; si no, es otra capa.
    pub profile: bool,
    /// La capa que ha fallado y como.
    pub why: String,
    /// Lo mismo, corto y en ingles; vacio si no se sabe mas.
    pub cause: String,
}

/// Si el sistema no deja aislar, por que: se comprueba con un hijo que muere sin llegar a ejecutar
/// nada. Una vez que se puede no se vuelve a probar. Si el hijo tarda en contestar no se espera: no
/// se sabe (`None`, sin recordarlo) y el lanzamiento, que si lo comprueba, dira.
pub fn refusal() -> Option<Refusal> {
    static ABLE: AtomicBool = AtomicBool::new(false);
    linked();
    if ABLE.load(Ordering::Acquire) {
        return None;
    }
    let probe = || {
        // El hijo no llega a usar el canal.
        let (channel, _ours) = std::os::unix::net::UnixStream::pair()?;
        let (zones, _) = crate::time::for_child()?;
        let memory_limit = SandboxConfig::default().memory_limit as u64;
        jail::probe(jail::Spawn { args: Vec::new(), env: Vec::new(), memory_limit, channel: channel.into(), zones })
    };
    match probe() {
        Ok(()) => {
            ABLE.store(true, Ordering::Release);
            None
        }
        Err(e) if e.kind() == io::ErrorKind::TimedOut => None,
        Err(e) => Some(Refusal { profile: jail::lacks_profile(&e), why: e.to_string(), cause: jail::cause_in_english(&e) }),
    }
}

/// Si este proceso fue lanzado por [`launch`] (no prueba que este aislado: ver
/// [`verify_current`]).
pub fn is_sandboxed_child() -> bool {
    linked();
    std::env::var_os(jail::MARK).is_some()
}

/// En Linux no hay dialogos de error que callar.
pub fn quiet_errors() {}

/// La biblioteca de C desde glibc 2.42 pone la guarda de la pila de cada hilo con
/// `MADV_GUARD_INSTALL`. En un nucleo sin ese consejo (antes de Linux 6.13) quita los permisos de la
/// guarda con `mprotect`, que el aislamiento niega: ese hilo no se crea, pero desde entonces todas
/// las pilas se piden por la via de siempre, que si vale. Este hilo, que no hace nada, es el que se
/// pierde.
fn learn_stack_guards() {
    if let Ok(thread) = std::thread::Builder::new().stack_size(64 << 10).spawn(|| {}) {
        let _ = thread.join();
    }
}

/// Toma el canal heredado del padre. Solo funciona una vez y en un hijo que ya se ha aislado.
pub fn child_channel(limits: Limits) -> io::Result<Channel> {
    static TAKEN: AtomicBool = AtomicBool::new(false);
    linked();
    if jail::status().sealed.is_none() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "sin canal heredado"));
    }
    if TAKEN.swap(true, Ordering::AcqRel) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "canal ya tomado"));
    }
    learn_stack_guards();
    // SAFETY: la entrada de antes de `main` comprobo que este descriptor es el heredado, y solo se
    // toma una vez.
    let socket = unsafe { OwnedFd::from_raw_fd(jail::CHANNEL_FD as i32) };
    Channel::from_inherited(socket, limits)
}

pub fn current_status() -> io::Result<SandboxStatus> {
    linked();
    Ok(jail::status())
}

/// Falla si el proceso actual no esta completamente aislado. El renderer debe llamarla antes de
/// procesar ninguna entrada.
pub fn verify_current() -> io::Result<SandboxStatus> {
    linked();
    jail::verify_entered().map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, format!("proceso no aislado: {e}")))
}

/// Como [`verify_current`]: en Linux todos los procesos aislados llevan lo mismo.
pub fn verify_current_media(_profile: MediaProfile) -> io::Result<SandboxStatus> {
    verify_current()
}

/// No hay proceso de GPU en Linux (es Direct3D): ninguno pasa por aislado.
pub fn verify_current_gpu() -> io::Result<SandboxStatus> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "no hay proceso de GPU en Linux"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_process_passes_as_isolated_without_being_launched() {
        assert_eq!(verify_current().unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(verify_current_media(MediaProfile::Strict).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(verify_current_gpu().unwrap_err().kind(), io::ErrorKind::Unsupported);
        let status = current_status().unwrap();
        assert!(status.sealed.is_none() && !status.pid_one && !is_sandboxed_child());
        assert_eq!(child_channel(Limits::default()).err().unwrap().kind(), io::ErrorKind::NotFound);
    }
}
