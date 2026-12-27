//! Procesos en Linux: `pidfd` para no confundir un PID reutilizado con el proceso abierto,
//! `/proc` para su memoria y los relojes de CPU del nucleo.
//!
//! Sin privilegios no se puede recuperar la prioridad que se baja, asi que pasar procesos a
//! segundo plano y volver no esta: se dice, en vez de hacerlo a medias.

use super::{MemoryUsage, ProcessAccess};
use sillar_sys_ffi::linux as libc;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

/// Niveles de `nice` de la prioridad alta y de la de fondo, respecto a la normal.
const RAISED: i32 = -10;
const LOWERED: i32 = 5;

/// Un proceso prestado: su PID y, salvo el actual, el `pidfd` que dice si sigue siendo el.
#[derive(Clone, Copy, Debug)]
pub struct BorrowedProcess<'a> {
    pid: u32,
    fd: Option<BorrowedFd<'a>>,
}

impl<'a> BorrowedProcess<'a> {
    pub(super) fn child(pid: u32, pidfd: BorrowedFd<'a>) -> BorrowedProcess<'a> {
        BorrowedProcess { pid, fd: Some(pidfd) }
    }

    /// Falla si el proceso ya se recogio y su PID puede ser de otro: se llama despues de leer lo
    /// que se haya leido por PID.
    fn still_there(&self) -> io::Result<()> {
        match self.fd.map(|fd| send_signal(fd, 0)) {
            Some(Err(e)) if e.raw_os_error() == Some(libc::ESRCH) => Err(e),
            _ => Ok(()),
        }
    }
}

fn send_signal(process: BorrowedFd<'_>, signal: i32) -> io::Result<()> {
    let none = std::ptr::null::<u8>();
    // SAFETY: `pidfd_send_signal(pidfd, signal, NULL, 0)`; sin informacion adjunta.
    let r = unsafe { libc::syscall(libc::SYS_PIDFD_SEND_SIGNAL, process.as_raw_fd(), signal, none, 0u32) };
    if r == -1 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn unsupported(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, format!("{what}: no disponible en Linux"))
}

pub(super) fn current_process() -> BorrowedProcess<'static> {
    BorrowedProcess { pid: std::process::id(), fd: None }
}

pub(super) fn current_pid() -> u32 {
    std::process::id()
}

pub(super) fn current_tid() -> u32 {
    libc::gettid() as u32
}

/// `private_bytes` es lo anonimo residente mas lo llevado al intercambio (como mide Chrome en
/// Linux): lo comprometido y nunca tocado no cuenta, a diferencia de Windows.
pub(super) fn memory_usage(process: BorrowedProcess<'_>) -> io::Result<MemoryUsage> {
    let status = std::fs::read_to_string(format!("/proc/{}/status", process.pid))?;
    process.still_there()?;
    Ok(MemoryUsage {
        private_bytes: kib(&status, "RssAnon")? + kib(&status, "VmSwap")?,
        working_set: kib(&status, "VmRSS")?,
        peak_working_set: kib(&status, "VmHWM")?,
    })
}

/// La cifra en kB de la linea `key:` de un archivo de `/proc`, en bytes. Un proceso sin memoria
/// propia (acabado o del nucleo) no la trae.
fn kib(text: &str, key: &str) -> io::Result<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':')?.split_whitespace().next()?.parse::<u64>().ok())
        .map(|k| k.saturating_mul(1024))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("sin {key}")))
}

#[derive(Debug)]
pub(super) struct Process {
    pidfd: OwnedFd,
    pid: u32,
    access: ProcessAccess,
}

impl Process {
    pub(super) fn open(pid: u32, access: ProcessAccess) -> io::Result<Process> {
        let id = i32::try_from(pid).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        // SAFETY: `pidfd_open(pid, 0)`, sin punteros; un PID invalido solo produce error.
        let fd = unsafe { libc::syscall(libc::SYS_PIDFD_OPEN, id, 0u32) };
        let fd = i32::try_from(fd).ok().filter(|fd| *fd >= 0).ok_or_else(io::Error::last_os_error)?;
        // SAFETY: descriptor recien devuelto por el sistema y nadie mas lo posee.
        let pidfd = unsafe { OwnedFd::from_raw_fd(fd) };
        Ok(Process { pidfd, pid, access })
    }

    pub(super) fn pid(&self) -> u32 {
        self.pid
    }

    pub(super) fn borrowed(&self) -> BorrowedProcess<'_> {
        BorrowedProcess { pid: self.pid, fd: Some(self.pidfd.as_fd()) }
    }

    pub(super) fn image_path(&self) -> io::Result<PathBuf> {
        let path = std::fs::read_link(format!("/proc/{}/exe", self.pid))?;
        self.borrowed().still_there()?;
        Ok(path)
    }

    pub(super) fn terminate(&self, wait: Duration) -> io::Result<()> {
        if self.access != ProcessAccess::Manage {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        send_signal(self.pidfd.as_fd(), libc::SIGKILL)?;
        let ms = i32::try_from(wait.as_millis()).unwrap_or(i32::MAX);
        let mut fds = libc::pollfd { fd: self.pidfd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: un solo elemento escribible; el descriptor vive mientras `self`.
        match libc::check(unsafe { libc::poll(&mut fds, 1, ms) })? {
            0 => Err(io::Error::new(io::ErrorKind::TimedOut, "el proceso no ha terminado")),
            _ => Ok(()),
        }
    }
}

pub(super) fn set_background(_process: BorrowedProcess<'_>, _background: bool) -> io::Result<()> {
    Err(unsupported("pasar un proceso a segundo plano"))
}

pub(super) fn set_realtime_media(_process: BorrowedProcess<'_>) -> io::Result<()> {
    Err(unsupported("subir la prioridad de otro proceso"))
}

fn nice(id: u32) -> io::Result<i32> {
    // SAFETY: `__errno_location` da el `errno` de este hilo, siempre escribible.
    unsafe { *libc::__errno_location() = 0 };
    let n = libc::getpriority(libc::PRIO_PROCESS, id);
    // -1 tambien es una prioridad: solo es error si lo dice `errno`.
    let e = io::Error::last_os_error();
    if n == -1 && e.raw_os_error() != Some(0) { Err(e) } else { Ok(n) }
}

/// La prioridad de un solo hilo (en Linux cada uno tiene la suya). Subirla pide privilegios.
fn set_nice(tid: u32, value: i32) -> io::Result<()> {
    libc::check(libc::setpriority(libc::PRIO_PROCESS, tid, value)).map(|_| ())
}

/// La prioridad normal: la del hilo principal la primera vez que se mira, antes de que nada de
/// aqui la cambie (quien cambia una la mira antes).
fn normal() -> io::Result<i32> {
    static NORMAL: OnceLock<i32> = OnceLock::new();
    match NORMAL.get() {
        Some(&n) => Ok(n),
        None => nice(std::process::id()).map(|n| *NORMAL.get_or_init(|| n)),
    }
}

fn raise(tid: u32) -> io::Result<()> {
    set_nice(tid, (normal()? + RAISED).max(-20))
}

pub(super) fn raise_current_thread() -> io::Result<()> {
    raise(current_tid())
}

/// El hilo se reconoce por su numero y por cuando empezo: uno acabado no se confunde con otro.
#[derive(Debug)]
pub(super) struct ThreadBoost {
    tid: u32,
    born: u64,
}

impl ThreadBoost {
    pub(super) fn current() -> io::Result<ThreadBoost> {
        let tid = current_tid();
        Ok(ThreadBoost { tid, born: started(tid)? })
    }

    fn check(&self) -> io::Result<()> {
        if started(self.tid)? == self.born { Ok(()) } else { Err(io::Error::new(io::ErrorKind::NotFound, "el hilo ya acabo")) }
    }

    pub(super) fn raise(&self) -> io::Result<()> {
        self.check()?;
        raise(self.tid)
    }

    pub(super) fn lower(&self) -> io::Result<()> {
        self.check()?;
        set_nice(self.tid, normal()?)
    }

    pub(super) fn raised(&self) -> io::Result<bool> {
        self.check()?;
        Ok(nice(self.tid)? < normal()?)
    }
}

/// Cuando empezo el hilo `tid` de este proceso, en ticks desde el arranque.
fn started(tid: u32) -> io::Result<u64> {
    let stat = std::fs::read_to_string(format!("/proc/self/task/{tid}/stat"))?;
    // Tras el nombre, entre parentesis y con lo que quiera dentro, va el campo 3; este es el 22.
    stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(19)?.parse().ok()).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

/// No hay planificador multimedia: nunca entra en el.
pub(super) fn set_audio_thread() -> io::Result<bool> {
    raise_current_thread()?;
    Ok(false)
}

pub(super) fn lower_current_thread() -> io::Result<()> {
    // El 0 es este hilo: un proceso aislado no puede nombrarlo por su numero.
    set_nice(0, (normal()? + LOWERED).min(19))
}

pub(super) fn cpu_time(process: BorrowedProcess<'_>) -> io::Result<Duration> {
    if process.fd.is_none() {
        return libc::clock(libc::CLOCK_PROCESS_CPUTIME_ID);
    }
    let mut id = 0;
    // SAFETY: `id` es escribible.
    let error = unsafe { libc::clock_getcpuclockid(process.pid as i32, &mut id) };
    if error != 0 {
        return Err(io::Error::from_raw_os_error(error));
    }
    let time = libc::clock(id)?;
    process.still_there()?;
    Ok(time)
}

pub(super) fn cpu_cycles(_process: BorrowedProcess<'_>) -> io::Result<u64> {
    Err(unsupported("contar ciclos de un proceso"))
}

pub(super) fn cycles_per_second() -> io::Result<f64> {
    Err(unsupported("contar ciclos de un proceso"))
}

/// De la primera linea de `/proc/stat`: todo menos el tiempo ocioso y el de espera de disco.
pub(super) fn system_busy_time() -> io::Result<Duration> {
    let stat = std::fs::read_to_string("/proc/stat")?;
    let hz = u64::try_from(libc::sysconf(libc::SC_CLK_TCK)).ok().filter(|&hz| hz > 0).ok_or_else(|| unsupported("ticks de reloj"))?;
    let line = stat.lines().next().and_then(|l| l.strip_prefix("cpu ")).ok_or(io::ErrorKind::InvalidData)?;
    // usuario, nice, nucleo, ocioso, disco, interrupciones, interrupciones diferidas y robado.
    let ticks: u64 = line.split_whitespace().take(8).enumerate().filter(|(i, _)| *i != 3 && *i != 4).filter_map(|(_, f)| f.parse::<u64>().ok()).sum();
    Ok(Duration::from_millis(ticks.saturating_mul(1000) / hz))
}

pub(super) fn current_thread_cpu_time() -> io::Result<Duration> {
    libc::clock(libc::CLOCK_THREAD_CPUTIME_ID)
}

/// Prioridad ociosa: planificacion `SCHED_IDLE` o el ultimo nivel de `nice`.
pub(super) fn current_is_background() -> io::Result<bool> {
    let pid = std::process::id();
    let policy = libc::check(libc::sched_getscheduler(pid as i32))?;
    Ok(policy & !libc::SCHED_RESET_ON_FORK == libc::SCHED_IDLE || nice(pid)? >= 19)
}

#[cfg(test)]
mod tests {
    use super::super::{Process, ProcessAccess, ThreadBoost, cpu_time, lower_current_thread, set_audio_thread};
    use super::*;

    /// Sin privilegios no se puede subir: entonces se dice y el hilo sigue como estaba.
    #[test]
    fn raising_a_thread_says_whether_it_could() {
        std::thread::spawn(|| {
            let boost = ThreadBoost::current().unwrap();
            assert!(!boost.raised().unwrap());
            match boost.raise() {
                Ok(()) => assert!(boost.raised().unwrap()),
                Err(e) => assert!(e.kind() == io::ErrorKind::PermissionDenied && !boost.raised().unwrap(), "{e}"),
            }
            boost.lower().unwrap();
            assert!(!boost.raised().unwrap());
            if let Err(e) = set_audio_thread() {
                assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
            }
            boost.lower().unwrap();
            lower_current_thread().unwrap();
            assert_eq!(nice(current_tid()).unwrap(), (normal().unwrap() + LOWERED).min(19));
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_thread_that_ended_is_not_another() {
        let boost = std::thread::spawn(|| ThreadBoost::current().unwrap()).join().unwrap();
        // `join` vuelve antes de que el nucleo retire el hilo del todo: se espera a que no este.
        let limit = std::time::Instant::now() + Duration::from_secs(60);
        while boost.raised().is_ok() && std::time::Instant::now() < limit {
            std::thread::yield_now();
        }
        assert!(boost.raised().is_err());
    }

    #[test]
    #[allow(clippy::disallowed_methods)] // en pruebas no hay renderers en creacion
    fn a_child_is_measured_and_terminated() {
        let mut child = std::process::Command::new("cat").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let query = Process::open(child.id(), ProcessAccess::QueryLimited).unwrap();
        assert!(query.image_path().unwrap().ends_with("cat"));
        assert!(query.memory_usage().unwrap().working_set > 0);
        cpu_time(query.borrowed()).unwrap();
        assert_eq!(query.terminate(Duration::from_secs(60)).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(query.set_background(true).unwrap_err().kind(), io::ErrorKind::Unsupported);
        Process::open(child.id(), ProcessAccess::Manage).unwrap().terminate(Duration::from_secs(60)).unwrap();
        assert!(!child.wait().unwrap().success());
        // Recogido, ya no se contesta por el.
        assert!(query.memory_usage().is_err() && cpu_time(query.borrowed()).is_err() && query.image_path().is_err());
    }
}
