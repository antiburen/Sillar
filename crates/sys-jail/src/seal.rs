//! Las capas que un proceso se pone a si mismo, cada una con su comprobacion: que una llamada acabe
//! bien no demuestra nada, asi que despues se relee del nucleo. Nada de aqui reserva memoria.

use crate::landlock;
use crate::seccomp::{self, Arch};
use crate::sys::{self, prctl};
use sillar_sys_ffi::linux_jail as k;
use std::fmt;

/// Solo se compila en las dos (`sillar_sys_ffi::linux` lo exige).
pub(crate) const ARCH: Arch = if cfg!(target_arch = "aarch64") { Arch::Aarch64 } else { Arch::X86_64 };

/// Descriptores abiertos como mucho: las 1024 fichas que el canal admite sin recoger y un margen
/// para el canal mismo, la entrada y la salida y lo abierto antes de encerrarse.
const OPEN_FILES: u64 = 1024 + 64;
/// Hilos (y procesos) que puede tener un hijo. Un renderer con 64 *workers* usa 69; una pestana mas
/// del mismo sitio suma otro tanto, y el de medios, con todos sus reproductores y decodificadores a
/// la vez, no llega a 500.
pub const MAX_TASKS: u64 = 1024;
/// El ultimo numero de capacidad que se mira; el nucleo dice antes cual es el suyo (`EINVAL`).
const CAPABILITIES: u64 = 64;

/// Lo que cambia de un tipo de proceso a otro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Memoria que puede comprometer (`RLIMIT_DATA`), en bytes. Cuenta enteras las pilas de los
    /// hilos aunque no se usen.
    pub data_bytes: u64,
    /// Hasta donde podra subirlo despues quien lo lanzo, con `prlimit`: sin privilegios no se puede
    /// pasar de aqui. El propio proceso no puede cambiar ninguno de los dos.
    pub data_ceiling: u64,
}

/// En que queda una mitigacion de ejecucion especulativa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speculation {
    /// El procesador no la necesita.
    NotAffected,
    /// Puesta para este proceso sin vuelta atras.
    Forced,
    /// El nucleo la tiene puesta para todos.
    AlwaysOn,
    /// El nucleo la tiene apagada para todos (lo decide quien administra el equipo).
    Off,
    /// El nucleo no sabe decir nada de ella.
    Unknown,
}

/// Lo que ha quedado puesto, para que quien lanzo el proceso lo sepa.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sealed {
    pub limits: Limits,
    /// La version de Landlock con la que se ha encerrado.
    pub landlock_abi: u32,
    /// Si el nucleo niega la memoria escribible y ejecutable (6.3 en adelante). Sin ello solo la
    /// niega el filtro.
    pub mdwe: bool,
    /// La de los saltos indirectos (Spectre, variante 2). La de las escrituras que se adelantan (variante 4, SSBD) no
    /// se pide: solo sirve para leer memoria del propio proceso, y aqui cada sitio tiene el suyo. Frena un interprete
    /// entre 1,3 y 2 veces, y Chromium y Firefox tampoco la ponen.
    pub indirect_branch: Speculation,
}

/// La capa que ha fallado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// La entrada antes de `main`.
    Entry,
    SingleThread,
    Limits,
    Capabilities,
    Dumpable,
    NoNewPrivs,
    Speculation,
    Mdwe,
    Landlock,
    Seccomp,
}

/// Que no se ha podido poner o no ha quedado puesto. `errno` es 0 si el nucleo no dio error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    pub step: Step,
    pub what: &'static str,
    pub errno: i32,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "aislamiento, {:?}: {}", self.step, self.what)?;
        if self.errno != 0 { write!(f, " (error {})", self.errno) } else { Ok(()) }
    }
}

impl std::error::Error for Error {}

fn error(step: Step, what: &'static str) -> impl Fn(i32) -> Error {
    move |errno| Error { step, what, errno }
}

fn require(ok: bool, step: Step, what: &'static str) -> Result<(), Error> {
    if ok { Ok(()) } else { Err(Error { step, what, errno: 0 }) }
}

/// Las capas, para que las pruebas puedan poner unas sin las otras.
pub(crate) mod layer {
    pub const LIMITS: u8 = 1;
    pub const CAPABILITIES: u8 = 2;
    pub const DUMPABLE: u8 = 4;
    pub const NO_NEW_PRIVS: u8 = 8;
    pub const SPECULATION: u8 = 16;
    pub const MDWE: u8 = 32;
    pub const LANDLOCK: u8 = 64;
    pub const SECCOMP: u8 = 128;
    pub const ALL: u8 = 255;
}

/// Aisla el proceso entero. Exige que solo tenga un hilo (capacidades y Landlock son de cada uno) y
/// `CAP_SETPCAP`, la de quien acaba de entrar en un espacio de usuarios suyo, si le queda alguna
/// capacidad en el conjunto limite. No hay vuelta atras; con un error, el proceso no vale.
pub fn seal(limits: Limits) -> Result<Sealed, Error> {
    apply(layer::ALL, limits)
}

pub(crate) fn apply(layers: u8, limits: Limits) -> Result<Sealed, Error> {
    let has = |l: u8| layers & l != 0;
    require(limits.data_bytes <= limits.data_ceiling, Step::Limits, "el tope de memoria pasa de su maximo")?;
    single_thread()?;
    let mut sealed = Sealed { limits, landlock_abi: 0, mdwe: false, indirect_branch: Speculation::Unknown };
    if has(layer::LIMITS) {
        set_limits(limits)?;
    }
    if has(layer::CAPABILITIES) {
        drop_capabilities()?;
    }
    if has(layer::DUMPABLE) {
        prctl(k::PR_SET_DUMPABLE, 0, 0).map_err(error(Step::Dumpable, "dejar de ser volcable"))?;
    }
    if has(layer::NO_NEW_PRIVS) {
        prctl(k::PR_SET_NO_NEW_PRIVS, 1, 0).map_err(error(Step::NoNewPrivs, "poner `no_new_privs`"))?;
    }
    if has(layer::SPECULATION) {
        sealed.indirect_branch = restrain(k::PR_SPEC_INDIRECT_BRANCH)?;
    }
    if has(layer::MDWE) {
        sealed.mdwe = deny_write_execute()?;
    }
    if has(layer::LANDLOCK) {
        sealed.landlock_abi = landlock::restrict()?;
    }
    if has(layer::SECCOMP) {
        install_filter()?;
    }
    check(layers, &sealed)?;
    Ok(sealed)
}

/// Relee del nucleo que sigue puesto lo que dice `sealed`, en el hilo que llama. Landlock no se
/// puede consultar y el filtro tapa la unica prueba: se comprueba al ponerlo, dentro de [`seal`].
pub fn verify(sealed: &Sealed) -> Result<(), Error> {
    check(layer::ALL, sealed)
}

pub(crate) fn check(layers: u8, sealed: &Sealed) -> Result<(), Error> {
    let has = |l: u8| layers & l != 0;
    if has(layer::LIMITS) {
        check_limits(sealed.limits)?;
    }
    if has(layer::CAPABILITIES) {
        check_capabilities()?;
    }
    if has(layer::DUMPABLE) {
        require(prctl(k::PR_GET_DUMPABLE, 0, 0) == Ok(0), Step::Dumpable, "sigue siendo volcable")?;
    }
    if has(layer::NO_NEW_PRIVS) {
        require(prctl(k::PR_GET_NO_NEW_PRIVS, 0, 0) == Ok(1), Step::NoNewPrivs, "`no_new_privs` no esta puesto")?;
    }
    if has(layer::SPECULATION) {
        require(speculation(k::PR_SPEC_INDIRECT_BRANCH)? == sealed.indirect_branch, Step::Speculation, "una mitigacion ha cambiado")?;
    }
    if has(layer::MDWE) && sealed.mdwe {
        require(prctl(k::PR_GET_MDWE, 0, 0) == Ok(k::PR_MDWE_REFUSE_EXEC_GAIN as i64), Step::Mdwe, "MDWE no esta puesto")?;
    }
    if has(layer::SECCOMP) {
        require(prctl(k::PR_GET_SECCOMP, 0, 0) == Ok(k::SECCOMP_MODE_FILTER as i64), Step::Seccomp, "no hay filtro")?;
        // Puede haber uno ajeno: el nuestro contesta `ENOTTY` donde el nucleo diria `EBADF`.
        // SAFETY: descriptor -1 y peticion 0: no hay punteros.
        let probe = unsafe { sys::raw(k::SYS_IOCTL, [u64::MAX, 0, 0, 0, 0]) };
        require(probe == Err(k::ENOTTY), Step::Seccomp, "el filtro que hay no es este")?;
    }
    Ok(())
}

fn single_thread() -> Result<(), Error> {
    // Con un solo hilo no hace nada; con mas, el nucleo responde `EINVAL`.
    // SAFETY: solo numeros.
    let r = unsafe { sys::raw(k::SYS_UNSHARE, [k::CLONE_THREAD, 0, 0, 0, 0]) };
    r.map(drop).map_err(error(Step::SingleThread, "el proceso no tiene un solo hilo"))
}

fn get_limit(resource: u64) -> Result<k::rlimit64, Error> {
    let mut old = k::rlimit64::default();
    // SAFETY: `old` es escribible; no hay limite nuevo.
    unsafe { sys::raw(k::SYS_PRLIMIT64, [0, resource, 0, (&raw mut old) as u64, 0]) }.map_err(error(Step::Limits, "leer un limite"))?;
    Ok(old)
}

/// (recurso, limite blando, limite duro).
fn wanted(l: Limits) -> [(u64, u64, u64); 6] {
    [
        (k::RLIMIT_DATA, l.data_bytes, l.data_ceiling),
        // Ni volcados con contenido de paginas ni escribir aunque tuviera un descriptor.
        (k::RLIMIT_CORE, 0, 0),
        (k::RLIMIT_FSIZE, 0, 0),
        (k::RLIMIT_MEMLOCK, 0, 0),
        (k::RLIMIT_MSGQUEUE, 0, 0),
        (k::RLIMIT_NOFILE, OPEN_FILES, OPEN_FILES),
    ]
}

fn set_limits(limits: Limits) -> Result<(), Error> {
    for (resource, soft, hard) in wanted(limits) {
        // Un tope heredado mas bajo se queda: subirlo pide privilegios.
        let max = hard.min(get_limit(resource)?.max);
        let new = k::rlimit64 { cur: soft.min(max), max };
        // SAFETY: `new` es legible; no se pide el anterior.
        unsafe { sys::raw(k::SYS_PRLIMIT64, [0, resource, (&raw const new) as u64, 0, 0]) }.map_err(error(Step::Limits, "poner un limite"))?;
        require(get_limit(resource)? == new, Step::Limits, "un limite no ha quedado como se puso")?;
    }
    Ok(())
}

/// Pone el tope de [`MAX_TASKS`]. Solo vale dentro de un espacio de usuarios propio, donde el nucleo
/// cuenta las tareas de ese espacio (fuera contaria todas las del usuario), y no para el
/// administrador.
pub(crate) fn limit_tasks() -> Result<(), Error> {
    let max = MAX_TASKS.min(get_limit(k::RLIMIT_NPROC)?.max);
    let new = k::rlimit64 { cur: max, max };
    // SAFETY: `new` es legible; no se pide el anterior.
    unsafe { sys::raw(k::SYS_PRLIMIT64, [0, k::RLIMIT_NPROC, (&raw const new) as u64, 0, 0]) }.map_err(error(Step::Limits, "poner el tope de hilos"))?;
    check_tasks()
}

pub(crate) fn check_tasks() -> Result<(), Error> {
    let now = get_limit(k::RLIMIT_NPROC)?;
    require(now.cur <= MAX_TASKS && now.max <= MAX_TASKS, Step::Limits, "no hay tope de hilos")
}

fn check_limits(limits: Limits) -> Result<(), Error> {
    for (resource, soft, hard) in wanted(limits) {
        let now = get_limit(resource)?;
        // El blando de la memoria lo puede subir quien lanzo el proceso, hasta el duro.
        let soft = if resource == k::RLIMIT_DATA { hard } else { soft };
        require(now.cur <= soft && now.max <= hard, Step::Limits, "un limite esta por encima")?;
    }
    Ok(())
}

/// Vacia los cinco conjuntos: limite, ambiental, efectivo, permitido y heredable.
fn drop_capabilities() -> Result<(), Error> {
    let fail = |what| error(Step::Capabilities, what);
    for cap in 0..CAPABILITIES {
        match prctl(k::PR_CAPBSET_READ, cap, 0) {
            Ok(0) => {}
            Ok(_) => drop(prctl(k::PR_CAPBSET_DROP, cap, 0).map_err(fail("vaciar el conjunto limite"))?),
            Err(k::EINVAL) => break,
            Err(e) => return Err(fail("leer el conjunto limite")(e)),
        }
    }
    prctl(k::PR_CAP_AMBIENT, k::PR_CAP_AMBIENT_CLEAR_ALL, 0).map_err(fail("vaciar las ambientales"))?;
    let header = k::cap_header { version: k::LINUX_CAPABILITY_VERSION_3, pid: 0 };
    let none = [k::cap_data::default(); 2];
    // SAFETY: la version 3 lee la cabecera y dos `cap_data`, que viven aqui.
    unsafe { sys::raw(k::SYS_CAPSET, [(&raw const header) as u64, none.as_ptr() as u64, 0, 0, 0]) }.map_err(fail("quitar las capacidades"))?;
    Ok(())
}

pub(crate) fn check_capabilities() -> Result<(), Error> {
    let fail = |what| error(Step::Capabilities, what);
    let mut header = k::cap_header { version: k::LINUX_CAPABILITY_VERSION_3, pid: 0 };
    let mut data = [k::cap_data::default(); 2];
    // SAFETY: la version 3 escribe dos `cap_data`; el nucleo puede escribir en la cabecera.
    unsafe { sys::raw(k::SYS_CAPGET, [(&raw mut header) as u64, data.as_mut_ptr() as u64, 0, 0, 0]) }.map_err(fail("leer las capacidades"))?;
    require(data.iter().all(|d| d.effective | d.permitted | d.inheritable == 0), Step::Capabilities, "quedan capacidades")?;
    for cap in 0..CAPABILITIES {
        match prctl(k::PR_CAPBSET_READ, cap, 0) {
            Ok(0) => {}
            Ok(_) => return require(false, Step::Capabilities, "queda algo en el conjunto limite"),
            Err(k::EINVAL) => break,
            Err(e) => return Err(fail("leer el conjunto limite")(e)),
        }
        require(prctl(k::PR_CAP_AMBIENT, k::PR_CAP_AMBIENT_IS_SET, cap) == Ok(0), Step::Capabilities, "queda una capacidad ambiental")?;
    }
    Ok(())
}

fn speculation(which: u64) -> Result<Speculation, Error> {
    const ENODEV: i32 = 19;
    Ok(match prctl(k::PR_GET_SPECULATION_CTRL, which, 0) {
        Ok(0) => Speculation::NotAffected,
        Ok(s) if s as u64 & k::PR_SPEC_FORCE_DISABLE != 0 => Speculation::Forced,
        // Sin `PR_SPEC_PRCTL` no la decide cada proceso.
        Ok(s) if s as u64 & k::PR_SPEC_PRCTL == 0 && s as u64 & k::PR_SPEC_DISABLE != 0 => Speculation::AlwaysOn,
        Ok(s) if s as u64 & k::PR_SPEC_PRCTL == 0 => Speculation::Off,
        // La decide cada proceso y este aun no la ha puesto.
        Ok(_) => return Err(Error { step: Step::Speculation, what: "una mitigacion sigue sin poner", errno: 0 }),
        Err(ENODEV | k::EINVAL) => Speculation::Unknown,
        Err(e) => return Err(error(Step::Speculation, "consultar una mitigacion")(e)),
    })
}

fn restrain(which: u64) -> Result<Speculation, Error> {
    // Falla donde no la decide cada proceso: lo que importa es lo que se lea despues.
    let set = prctl(k::PR_SET_SPECULATION_CTRL, which, k::PR_SPEC_FORCE_DISABLE);
    speculation(which).map_err(|e| Error { errno: set.err().unwrap_or(e.errno), ..e })
}

/// Si el nucleo lo tiene, niega las paginas escribibles y ejecutables y las que pasen a ejecutables.
fn deny_write_execute() -> Result<bool, Error> {
    match prctl(k::PR_SET_MDWE, k::PR_MDWE_REFUSE_EXEC_GAIN, 0) {
        Ok(_) => Ok(true),
        Err(k::EINVAL) => Ok(false),
        Err(e) => Err(error(Step::Mdwe, "poner MDWE")(e)),
    }
}

/// Pone el filtro en todos los hilos. Exige `no_new_privs`.
pub(crate) fn install_filter() -> Result<(), Error> {
    #[allow(unused_mut)]
    let mut program = seccomp::build(ARCH, k::getpid() as u32).ok_or(Error { step: Step::Seccomp, what: "el filtro no cabe", errno: 0 })?;
    #[cfg(feature = "pruebas")]
    if crate::trace::on() {
        program.trap();
    }
    let insns = program.instructions();
    let fprog = k::sock_fprog { len: insns.len() as u16, filter: insns.as_ptr().cast() };
    // SAFETY: `fprog` describe `insns`, que tienen la forma de `struct sock_filter` y viven durante
    // la llamada; el nucleo las copia.
    let r = unsafe { sys::raw(k::SYS_SECCOMP, [k::SECCOMP_SET_MODE_FILTER, k::SECCOMP_FILTER_FLAG_TSYNC, (&raw const fprog) as u64, 0, 0]) };
    // Con `TSYNC`, un valor positivo es el hilo que no se ha podido poner: nada ha cambiado.
    require(r.map_err(error(Step::Seccomp, "poner el filtro"))? == 0, Step::Seccomp, "un hilo se ha quedado sin filtro")
}
