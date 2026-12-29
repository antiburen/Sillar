//! El lado del navegador: `clone` con sus espacios de nombres y `execve` del propio ejecutable.
//!
//! Todos los hijos se crean desde un hilo que vive lo que el proceso: la senal que mata a un hijo
//! cuando muere el navegador (`PR_SET_PDEATHSIG`) salta cuando acaba el **hilo** que lo creo.
//!
//! Entre `clone` y `execve` el hijo es una copia de un proceso con varios hilos: solo llamadas
//! directas, sin reservar memoria ni tomar cerrojos.
//!
//! El hilo lanzador solo crea: el aviso del hijo se espera en el hilo que llama ([`launch`]) o en
//! uno propio ([`launch_detached`]), asi que un hijo que no avisa no retrasa a los demas. Hasta que
//! se le ha mirado desde fuera y se le da paso, el hijo no corre nada propio.

use crate::child::Child;
use crate::enter::MARK;
use crate::seal::Limits;
use crate::sys::{self, Failure, exit, prctl, write_file};
use crate::{outside, seal};
use sillar_sys_ffi::{linux, linux_jail as k};
use std::ffi::{CString, OsString, c_char, c_int};
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

/// Donde encuentra el hijo el socket del canal, la base de zonas horarias y, hasta que entra en
/// `main`, el aviso. El que queda libre entre medias es para `/proc/meminfo`.
pub const CHANNEL_FD: u64 = 3;
pub const ZONES_FD: u64 = 4;
pub(crate) const STATUS_FD: u64 = 6;
/// A partir de aqui se apartan los descriptores antes de ponerlos en su sitio.
const ASIDE: u64 = 100;

/// Lo que se le suma al tope de memoria: `RLIMIT_DATA` cuenta enteras las pilas de los hilos, y las
/// de la pagina, sus *workers* y el compilador de guiones suman del orden de 2,5 GiB sin usarse.
pub const STACK_MARGIN: u64 = 3 << 30;
/// Lo que se podra subir despues el tope (la memoria de WebAssembly que se conceda).
pub const GROWTH: u64 = 8 << 30;

/// Los espacios de nombres propios de cada hijo.
pub(crate) const NAMESPACES: u64 =
    k::CLONE_NEWUSER | k::CLONE_NEWPID | k::CLONE_NEWNET | k::CLONE_NEWIPC | k::CLONE_NEWNS | k::CLONE_NEWUTS | k::CLONE_NEWCGROUP;

/// Cuanto se espera a que el hijo avise, en tramos (cada uno cuenta lo que se ha esperado de
/// verdad: un proceso parado no los gasta).
const SLICE: Duration = Duration::from_millis(500);
const SLICES: u32 = 120;
/// Y lo que espera [`probe`], que se llama desde quien no puede quedarse parado.
const PROBE_SLICES: u32 = 10;

/// Lo que se lanza.
#[derive(Debug)]
pub struct Spawn {
    /// Argumentos tras el nombre del ejecutable.
    pub args: Vec<OsString>,
    /// El entorno entero del hijo, ademas de la marca.
    pub env: Vec<(OsString, OsString)>,
    /// Memoria que puede comprometer, sin contar [`STACK_MARGIN`].
    pub memory_limit: u64,
    /// El extremo del canal que hereda el hijo, en [`CHANNEL_FD`].
    pub channel: OwnedFd,
    /// La base de zonas horarias, de solo lectura, que hereda en [`ZONES_FD`].
    pub zones: OwnedFd,
}

pub(crate) fn limits(memory_limit: u64) -> Limits {
    let data_bytes = memory_limit.saturating_add(STACK_MARGIN);
    Limits { data_bytes, data_ceiling: data_bytes.saturating_add(GROWTH) }
}

/// Relanza el propio ejecutable aislado y vuelve cuando lo ha comprobado desde fuera. Con
/// cualquier fallo el hijo muere y el error dice que no ha quedado puesto.
pub fn launch(spawn: Spawn) -> io::Result<Arc<Child>> {
    unborn(spawn)?.confirm(true, SLICES)
}

/// Como [`launch`], sin esperar al hijo: vuelve nada mas crearlo y un hilo propio lo comprueba. No
/// corre nada de lo suyo hasta entonces; si no pasa (o no avisa a tiempo) se le mata, y quien lo
/// lanzo lo ve acabar.
pub fn launch_detached(spawn: Spawn) -> io::Result<Arc<Child>> {
    detached(spawn, SLICES)
}

pub(crate) fn detached(spawn: Spawn, patience: u32) -> io::Result<Arc<Child>> {
    let unborn = unborn(spawn)?;
    let child = unborn.child.clone();
    std::thread::Builder::new().name("sillar-aislando".into()).stack_size(256 << 10).spawn(move || {
        let child = unborn.child.clone();
        if let Err(e) = unborn.confirm(true, patience) {
            let _ = child.kill();
            eprintln!("sillar: un proceso aislado no ha arrancado: {e}");
        }
    })?;
    Ok(child)
}

/// Como [`launch`], para saber si el sistema deja: el hijo muere sin haber salido de la entrada,
/// sin llegar a `main`. Espera mucho menos: un error [`io::ErrorKind::TimedOut`] no dice que no
/// deje.
pub fn probe(spawn: Spawn) -> io::Result<()> {
    unborn(spawn)?.confirm(false, PROBE_SLICES).map(drop)
}

/// Un hijo creado y aun sin comprobar: espera parado a que se le de paso.
struct Unborn {
    child: Arc<Child>,
    status: UnixStream,
}

fn unborn(spawn: Spawn) -> io::Result<Unborn> {
    on_launcher(move || start(spawn))?
}

impl Unborn {
    /// Espera su aviso, lo mira desde fuera y, con `release`, le da paso.
    fn confirm(self, release: bool, patience: u32) -> io::Result<Arc<Child>> {
        await_ready(&self.status, &self.child, patience)?;
        let outside = outside::check(self.child.pid());
        outside.map_err(|why| io::Error::new(io::ErrorKind::PermissionDenied, format!("aislamiento incompleto, visto desde fuera: {why}")))?;
        if release {
            (&self.status).write_all(b"G")?;
        }
        Ok(self.child)
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// Ejecuta `job` en el hilo lanzador y espera lo que devuelva.
fn on_launcher<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> io::Result<T> {
    static LAUNCHER: Mutex<Option<mpsc::Sender<Job>>> = Mutex::new(None);
    let gone = || io::Error::other("el hilo lanzador ha muerto");
    let (done, result) = mpsc::channel();
    {
        let mut launcher = LAUNCHER.lock().unwrap_or_else(|p| p.into_inner());
        if launcher.is_none() {
            sys::keep_dead_children().map_err(io::Error::from_raw_os_error)?;
            raise_open_files()?;
            let (jobs, queue) = mpsc::channel::<Job>();
            // No acaba nunca: con el acabarian los hijos que ha creado.
            std::thread::Builder::new().name("sillar-lanzador".into()).spawn(move || queue.into_iter().for_each(|job| job()))?;
            *launcher = Some(jobs);
        }
        let job: Job = Box::new(move || drop(done.send(job())));
        launcher.as_ref().ok_or_else(gone)?.send(job).map_err(|_| gone())?;
    }
    result.recv().map_err(|_| gone())
}

/// El nucleo cuenta los descriptores en vuelo por usuario y los compara con el limite de quien
/// envia: con el blando de siempre, un hijo que no lee impediria compartir con los demas.
fn raise_open_files() -> io::Result<()> {
    let mut now = k::rlimit64::default();
    let call = |new: u64, old: u64| {
        // SAFETY: cada puntero es nulo o a un `rlimit64` vivo.
        unsafe { sys::raw(k::SYS_PRLIMIT64, [0, k::RLIMIT_NOFILE, new, old, 0]) }.map_err(io::Error::from_raw_os_error)
    };
    call(0, (&raw mut now) as u64)?;
    let new = k::rlimit64 { cur: now.max, max: now.max };
    call((&raw const new) as u64, 0).map(drop)
}

/// Todo lo que el hijo necesita entre `clone` y `execve`, preparado antes.
struct Plan {
    argv: Vec<*const c_char>,
    envp: Vec<*const c_char>,
    channel: u64,
    zones: u64,
    status: u64,
    null: u64,
    uid_map: String,
    gid_map: String,
    /// Se conserva la salida de errores (la traza de las pruebas).
    keep_stderr: bool,
}

fn c_string(s: Vec<u8>) -> io::Result<CString> {
    CString::new(s).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "un argumento o variable lleva un byte nulo"))
}

/// El entorno del hijo: lo pedido, y la marca.
fn environment(env: Vec<(OsString, OsString)>, limits: Limits) -> io::Result<Vec<CString>> {
    let mut out = Vec::new();
    for (name, value) in env {
        let mut entry = name.into_vec();
        if entry.is_empty() || entry.contains(&b'=') || entry.to_ascii_uppercase().starts_with(MARK.as_bytes()) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "nombre de variable no admitido"));
        }
        entry.push(b'=');
        entry.extend(value.into_vec());
        out.push(c_string(entry)?);
    }
    out.push(c_string(format!("{MARK}={},{}", limits.data_bytes, limits.data_ceiling).into_bytes())?);
    Ok(out)
}

fn pointers(strings: &[CString]) -> Vec<*const c_char> {
    strings.iter().map(|s| s.as_ptr()).chain([std::ptr::null()]).collect()
}

/// El administrador no esta sujeto a `RLIMIT_NPROC`, y en su espacio el hijo seria el de fuera: no
/// se aisla.
fn refuse_root(uid: u32, euid: u32) -> io::Result<()> {
    if uid == 0 || euid == 0 {
        let why = "aislamiento: el navegador corre como administrador (root) y asi no se puede aislar; hay que arrancarlo como usuario";
        return Err(refused(false, "the browser is running as root; start it as a regular user".into(), why.into()));
    }
    Ok(())
}

/// Crea el hijo, en el hilo lanzador.
fn start(spawn: Spawn) -> io::Result<Unborn> {
    refuse_root(k::getuid(), linux::geteuid())?;
    let limits = limits(spawn.memory_limit);
    let mut args = vec![c_string(std::env::current_exe()?.into_os_string().into_vec())?];
    for a in spawn.args {
        args.push(c_string(a.into_vec())?);
    }
    #[allow(unused_mut)]
    let mut env = environment(spawn.env, limits)?;
    #[allow(unused_mut)]
    let mut keep_stderr = false;
    #[cfg(feature = "pruebas")]
    if crate::trace::wanted() {
        keep_stderr = true;
        env.push(c_string(format!("{}=1", crate::trace::VARIABLE).into_bytes())?);
    }
    let (status, theirs) = UnixStream::pair()?;
    let null = OpenOptions::new().read(true).write(true).open("/dev/null")?;
    let (uid, gid) = (linux::geteuid(), k::getgid());
    let plan = Plan {
        argv: pointers(&args),
        envp: pointers(&env),
        channel: spawn.channel.as_raw_fd() as u64,
        zones: spawn.zones.as_raw_fd() as u64,
        status: theirs.as_raw_fd() as u64,
        null: null.as_raw_fd() as u64,
        uid_map: format!("{uid} {uid} 1"),
        gid_map: format!("{gid} {gid} 1"),
        keep_stderr,
    };
    // SAFETY: `exec_isolated` solo hace llamadas directas con lo preparado en `plan`.
    let (pid, pidfd) = unsafe { spawn_in(NAMESPACES, || exec_isolated(&plan)) }.map_err(|e| no_namespaces("clone", e))?;
    // Desde aqui, soltar `child` lo mata y lo recoge.
    let child = Arc::new(Child::new(pid, pidfd, limits.data_ceiling));
    drop((theirs, null, spawn.channel, spawn.zones));
    Ok(Unborn { child, status })
}

/// `clone` como `fork`, con los espacios `flags`; en el hijo llama a `body` y, si vuelve, sale.
///
/// # Safety
/// `body` corre en una copia con un solo hilo de un proceso que puede tener varios: no puede reservar
/// memoria ni tomar cerrojos.
pub(crate) unsafe fn spawn_in(flags: u64, body: impl FnOnce()) -> Result<(u32, OwnedFd), i32> {
    let mut pidfd: c_int = -1;
    // SAFETY: sin pila propia el hijo sigue en una copia de la del que llama; `pidfd` es escribible.
    let pid = unsafe { sys::raw(k::SYS_CLONE, [flags | k::CLONE_PIDFD | k::SIGCHLD, 0, (&raw mut pidfd) as u64, 0, 0]) }?;
    if pid == 0 {
        body();
        exit(127);
    }
    // SAFETY: el nucleo acaba de instalar este descriptor para quien llama.
    Ok((pid as u32, unsafe { OwnedFd::from_raw_fd(pidfd) }))
}

/// Entre `clone` y `execve`. Solo vuelve si algo falla, despues de contarlo.
fn exec_isolated(plan: &Plan) {
    let mut status = plan.status;
    let failure = match prepare(plan, &mut status) {
        Ok(()) => {
            // SAFETY: ruta estatica y vectores acabados en nulo de cadenas que viven en el padre,
            // copiadas aqui.
            let r = unsafe { sys::raw(k::SYS_EXECVE, [c"/proc/self/exe".as_ptr() as u64, plan.argv.as_ptr() as u64, plan.envp.as_ptr() as u64, 0, 0]) };
            Failure::new("execve", r.err().unwrap_or(0))
        }
        Err(failure) => failure,
    };
    failure.report(status);
}

/// Los mapas de identidades, el tope de espacios, las capacidades que han de pasar `execve` y los
/// descriptores.
pub(crate) fn map_identity(uid_map: &[u8], gid_map: &[u8]) -> Result<(), Failure> {
    // Sin permiso del sistema (AppArmor en Ubuntu), `clone` dice que si y falla esto.
    write_file(c"/proc/self/setgroups", b"deny").map_err(Failure::userns("setgroups"))?;
    write_file(c"/proc/self/uid_map", uid_map).map_err(Failure::userns("uid_map"))?;
    write_file(c"/proc/self/gid_map", gid_map).map_err(Failure::userns("gid_map"))?;
    // En el espacio nuevo: nada de lo de dentro podra crear otro.
    write_file(c"/proc/sys/user/max_user_namespaces", b"0").map_err(Failure::at("el tope de espacios de usuario"))
}

fn prepare(plan: &Plan, status: &mut u64) -> Result<(), Failure> {
    prctl(k::PR_SET_PDEATHSIG, 9, 0).map_err(Failure::at("morir con el navegador"))?;
    map_identity(plan.uid_map.as_bytes(), plan.gid_map.as_bytes())?;
    keep_across_exec().map_err(Failure::at("las capacidades para montar la raiz"))?;
    place_descriptors(plan, status).map_err(Failure::at("los descriptores"))?;
    let none = 0u64;
    // SAFETY: `none` es un conjunto de senales vacio de 8 bytes.
    unsafe { sys::raw(k::SYS_RT_SIGPROCMASK, [k::SIG_SETMASK, (&raw const none) as u64, 0, 8, 0]) }.map_err(Failure::at("las senales"))?;
    Ok(())
}

/// `execve` quita las capacidades a quien no es el administrador del espacio, salvo las ambientales.
fn keep_across_exec() -> Result<(), i32> {
    let header = k::cap_header { version: k::LINUX_CAPABILITY_VERSION_3, pid: 0 };
    let mut data = [k::cap_data::default(); 2];
    // SAFETY: la version 3 escribe dos `cap_data`.
    unsafe { sys::raw(k::SYS_CAPGET, [(&raw const header) as u64, data.as_mut_ptr() as u64, 0, 0, 0]) }?;
    data[0].inheritable |= 1 << k::CAP_SYS_ADMIN | 1 << k::CAP_SETPCAP;
    // SAFETY: la version 3 lee la cabecera y dos `cap_data`.
    unsafe { sys::raw(k::SYS_CAPSET, [(&raw const header) as u64, data.as_ptr() as u64, 0, 0, 0]) }?;
    for cap in [k::CAP_SYS_ADMIN, k::CAP_SETPCAP] {
        prctl(k::PR_CAP_AMBIENT, k::PR_CAP_AMBIENT_RAISE, cap)?;
    }
    Ok(())
}

/// Entrada y salidas a `/dev/null` (nunca el terminal), el canal en 3, las zonas en 4, el aviso en 6
/// y nada mas.
fn place_descriptors(plan: &Plan, status: &mut u64) -> Result<(), i32> {
    let aside = |fd| {
        // SAFETY: solo numeros.
        unsafe { sys::raw(k::SYS_FCNTL, [fd, k::F_DUPFD_CLOEXEC, ASIDE, 0, 0]) }.map(|n| n as u64)
    };
    let put = |from, to| {
        // SAFETY: solo numeros.
        unsafe { sys::raw(k::SYS_DUP3, [from, to, 0, 0, 0]) }.map(drop)
    };
    // Antes de pisar nada, todo a numeros altos: cualquiera podria estar ya en un sitio final.
    *status = aside(*status)?;
    let channel = aside(plan.channel)?;
    let zones = aside(plan.zones)?;
    let null = aside(plan.null)?;
    for standard in 0..if plan.keep_stderr { 2 } else { 3 } {
        put(null, standard)?;
    }
    put(channel, CHANNEL_FD)?;
    put(zones, ZONES_FD)?;
    put(*status, STATUS_FD)?;
    *status = STATUS_FD;
    // El de `/proc/meminfo` puede venir ocupado por algo heredado.
    // SAFETY: solo numeros.
    let _ = unsafe { sys::raw(k::SYS_CLOSE, [STATUS_FD - 1, 0, 0, 0, 0]) };
    // SAFETY: solo numeros.
    unsafe { sys::raw(k::SYS_CLOSE_RANGE, [STATUS_FD + 1, u64::from(u32::MAX), 0, 0, 0]) }.map(drop)
}

/// El error de no poder aislar: lo que se cuenta y, aparte, su causa en ingles.
#[derive(Debug)]
struct Refused {
    /// El nucleo crea los espacios y no deja usarlos: lo que hace AppArmor a quien no tiene perfil.
    unusable: bool,
    cause: String,
    message: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Refused {}

fn refused(unusable: bool, cause: String, message: String) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, Refused { unusable, cause, message })
}

fn details(error: &io::Error) -> Option<&Refused> {
    error.get_ref().and_then(|e| e.downcast_ref::<Refused>())
}

/// El error de no poder crear los espacios, con lo que hay que hacer en la misma frase.
fn no_namespaces(what: &str, errno: i32) -> io::Error {
    // Si `clone` los da y falla lo de despues, es AppArmor; si no los da, el nucleo o el contenedor.
    let unusable = what != "clone";
    let remedy = if unusable {
        "dale a la ruta del ejecutable un perfil de AppArmor con `userns,` (el paquete de Sillar lo deja puesto en /opt/sillar)"
    } else {
        "permite los espacios de usuario sin privilegios (en un contenedor, con un perfil de seguridad que los deje crear; en un Debian \
         antiguo, con sudo sysctl kernel.unprivileged_userns_clone=1)"
    };
    let message = format!("aislamiento, espacios de usuario: el sistema no deja crearlos a este programa ({what}, error {errno}): {remedy}");
    refused(unusable, format!("user namespaces, {what}, errno {errno}"), message)
}

/// Si el fallo de [`launch`] o [`probe`] es el que arregla un perfil de AppArmor.
pub fn lacks_profile(error: &io::Error) -> bool {
    details(error).is_some_and(|e| e.unusable)
}

/// La causa de un fallo de [`launch`] o [`probe`], corta y en ingles; vacia si no se sabe mas.
pub fn cause_in_english(error: &io::Error) -> String {
    details(error).map(|e| e.cause.clone()).unwrap_or_default()
}

/// La causa en ingles de un fallo que el hijo cuenta: la capa, si su nombre vale, y el error.
fn layer_cause(what: &str, errno: i32) -> String {
    let layer = ["Landlock", "seccomp", "MDWE", "no_new_privs"].into_iter().find(|layer| what.starts_with(layer));
    let errno = (errno != 0).then(|| format!("errno {errno}"));
    layer.map(str::to_string).into_iter().chain(errno).collect::<Vec<_>>().join(", ")
}

/// Lee el aviso del hijo: `R` si esta listo; `F`, numero de error y texto si algo ha fallado.
fn await_ready(status: &UnixStream, child: &Child, patience: u32) -> io::Result<()> {
    status.set_read_timeout(Some(SLICE))?;
    let mut said = Vec::new();
    let mut slices = 0;
    let mut buf = [0u8; 256];
    while said.first() != Some(&b'R') {
        match (&mut &*status).read(&mut buf) {
            Ok(0) => break,
            Ok(n) if said.len() < 1024 => said.extend_from_slice(&buf[..n]),
            Ok(_) => break,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                slices += 1;
                if slices >= patience {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "aislamiento: el hijo no avisa de que este aislado"));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    match said.split_first() {
        Some((b'R', _)) => Ok(()),
        Some((b'F', rest)) if rest.len() >= 4 => {
            let errno = i32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]);
            let what = String::from_utf8_lossy(&rest[4..]);
            if let Some(step) = what.strip_prefix(sys::USERNS) {
                return Err(no_namespaces(step, errno));
            }
            let cause = layer_cause(&what, errno);
            let errno = if errno == 0 { String::new() } else { format!(" (error {errno})") };
            Err(refused(false, cause, format!("aislamiento, {what}{errno}")))
        }
        _ => {
            let end = child.wait(Some(SLICE * SLICES))?;
            let end = match end {
                Some(code) if code >= crate::child::SIGNALED => format!("senal {}", code - crate::child::SIGNALED),
                Some(code) => format!("codigo {code}"),
                None => "sigue vivo".into(),
            };
            Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("aislamiento: el hijo ha acabado antes de aislarse ({end})")))
        }
    }
}

/// La capa de un fallo de [`seal::seal`], para contarlo sin reservar memoria.
pub(crate) fn step_name(step: seal::Step) -> &'static str {
    use seal::Step as S;
    match step {
        S::Entry => "entrada",
        S::SingleThread => "un solo hilo",
        S::Limits => "limites",
        S::Capabilities => "capacidades",
        S::Dumpable => "no volcable",
        S::NoNewPrivs => "no_new_privs",
        S::Speculation => "especulacion",
        S::Mdwe => "MDWE",
        S::Landlock => "Landlock",
        S::Seccomp => "seccomp",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// El perfil arregla que no se pueda usar el espacio, no que no se cree.
    #[test]
    fn only_an_unusable_namespace_asks_for_a_profile() {
        assert!(lacks_profile(&no_namespaces("uid_map", 1)));
        assert!(!lacks_profile(&no_namespaces("clone", 1)));
        assert!(!lacks_profile(&io::Error::other("otra cosa")));
    }

    /// Quien no ve la ventana solo tiene esta linea: una frase que dice que hacer, segun la causa.
    #[test]
    fn without_namespaces_one_sentence_says_what_to_do() {
        for (what, remedy) in [("uid_map", "perfil de AppArmor con `userns,`"), ("clone", "permite los espacios de usuario sin privilegios")] {
            let said = no_namespaces(what, 1).to_string();
            assert!(said.contains(remedy), "{said}");
            assert!(!said.contains(". ") && !said.contains('\n'), "{said}");
        }
    }

    /// A quien no lee español se le dice la causa sin el resto del mensaje.
    #[test]
    fn the_cause_in_english_names_the_layer_and_the_error() {
        assert_eq!(cause_in_english(&no_namespaces("setgroups", 13)), "user namespaces, setgroups, errno 13");
        assert_eq!(layer_cause("Landlock: crear las reglas", 95), "Landlock, errno 95");
        assert_eq!(layer_cause("la raiz: pivot_root", 13), "errno 13");
        assert_eq!(layer_cause("el navegador no ha dado paso", 0), "");
        assert_eq!(cause_in_english(&io::Error::other("otra cosa")), "");
    }

    #[test]
    fn the_environment_is_only_what_was_asked_and_the_mark() {
        let l = Limits { data_bytes: 1, data_ceiling: 2 };
        let env = environment(vec![("A".into(), "1=2".into())], l).unwrap();
        assert_eq!(env.iter().map(|c| c.to_str().unwrap()).collect::<Vec<_>>(), ["A=1=2", "SILLAR_SANDBOX=1,2"]);
        for bad in ["", "A=B", "SILLAR_SANDBOX", "sillar_sandbox_ipc"] {
            assert!(environment(vec![(bad.into(), "x".into())], l).is_err(), "{bad}");
        }
        assert!(environment(vec![("A".into(), "\0".into())], l).is_err());
    }

    #[test]
    fn the_stacks_have_their_margin_and_nothing_overflows() {
        let l = limits(1 << 30);
        assert_eq!((l.data_bytes, l.data_ceiling), ((1 << 30) + STACK_MARGIN, (1 << 30) + STACK_MARGIN + GROWTH));
        assert_eq!(limits(u64::MAX), Limits { data_bytes: u64::MAX, data_ceiling: u64::MAX });
    }

    /// Lo que se lee de un aviso, sin hijo de verdad.
    #[test]
    fn the_report_names_what_failed() {
        let said = |bytes: &[u8]| {
            let (read, mut write) = UnixStream::pair().unwrap();
            write.write_all(bytes).unwrap();
            drop(write);
            // Un hijo cualquiera ya acabado.
            // SAFETY: el hijo sale sin hacer nada.
            let (pid, pidfd) = unsafe { spawn_in(0, || exit(7)) }.unwrap();
            await_ready(&read, &Child::new(pid, pidfd, 0), SLICES).map_err(|e| e.to_string())
        };
        assert_eq!(said(b"R"), Ok(()));
        assert_eq!(said(b"F\x0d\0\0\0la raiz: pivot_root").unwrap_err(), "aislamiento, la raiz: pivot_root (error 13)");
        assert!(said(&[&b"F\x01\0\0\0"[..], sys::USERNS.as_bytes(), b"uid_map"].concat()).unwrap_err().contains("espacios de usuario"));
        assert!(said(b"").unwrap_err().ends_with("(codigo 7)"));
        assert!(said(b"F\x01").unwrap_err().ends_with("(codigo 7)"), "un aviso a medias no es un aviso");
    }

    /// Un hijo que ni avisa ni acaba no deja a `launch` esperando para siempre.
    #[test]
    fn a_silent_child_is_not_waited_for_forever() {
        let (read, _write) = UnixStream::pair().unwrap();
        // SAFETY: el hijo solo duerme.
        let (pid, pidfd) = unsafe { spawn_in(0, || std::thread::sleep(Duration::from_secs(600))) }.unwrap();
        let error = await_ready(&read, &Child::new(pid, pidfd, 0), 2).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
}
