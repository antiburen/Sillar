//! Un hijo lanzado: se le espera, se le mata y se le cambia el tope de memoria por su `pidfd`, que
//! no puede acabar senalando a otro proceso.

use crate::launch::STACK_MARGIN;
use crate::sys;
use sillar_sys_ffi::{linux, linux_jail as k};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Lo que [`Child::wait`] suma al numero de la senal que mato al hijo. Los codigos de salida de Linux
/// no pasan de 255.
pub const SIGNALED: u32 = 0x100;

/// Un hijo. Al soltarlo se le mata y se le recoge.
#[derive(Debug)]
pub struct Child {
    pid: u32,
    pidfd: OwnedFd,
    data_ceiling: u64,
    /// Como acabo, desde que se recoge: despues su PID puede ser de otro.
    end: Mutex<Option<u32>>,
}

impl Child {
    pub(crate) fn new(pid: u32, pidfd: OwnedFd, data_ceiling: u64) -> Child {
        Child { pid, pidfd, data_ceiling, end: Mutex::new(None) }
    }

    /// Su PID visto desde quien lo lanzo (dentro, el hijo es el 1).
    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn pidfd(&self) -> BorrowedFd<'_> {
        self.pidfd.as_fd()
    }

    fn end(&self) -> MutexGuard<'_, Option<u32>> {
        self.end.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Espera a que acabe, como mucho `timeout` (`None`: lo que haga falta). Da su codigo de
    /// salida, o [`SIGNALED`] mas la senal que lo mato; `None` si sigue vivo.
    pub fn wait(&self, timeout: Option<Duration>) -> io::Result<Option<u32>> {
        if let Some(end) = *self.end() {
            return Ok(Some(end));
        }
        if !self.ended_within(timeout)? {
            return Ok(None);
        }
        let mut end = self.end();
        if end.is_none() {
            let mut info = k::siginfo { si_signo: 0, si_errno: 0, si_code: 0, pad: 0, si_pid: 0, si_uid: 0, si_status: 0, rest: [0; 25] };
            let fd = self.pidfd.as_raw_fd() as u64;
            // SAFETY: `info` es escribible y del tamano de un `siginfo_t`; sin `rusage`.
            unsafe { sys::raw(k::SYS_WAITID, [k::P_PIDFD, fd, (&raw mut info) as u64, k::WEXITED, 0]) }.map_err(io::Error::from_raw_os_error)?;
            let status = info.si_status as u32;
            *end = Some(if info.si_code == k::CLD_EXITED { status } else { SIGNALED + status });
        }
        Ok(*end)
    }

    /// El `pidfd` se puede leer cuando el proceso ha acabado.
    fn ended_within(&self, timeout: Option<Duration>) -> io::Result<bool> {
        let until = timeout.and_then(|t| Instant::now().checked_add(t));
        loop {
            let ms = match until {
                None => -1,
                Some(u) => i32::try_from(u.saturating_duration_since(Instant::now()).as_nanos().div_ceil(1_000_000)).unwrap_or(i32::MAX),
            };
            let mut fds = linux::pollfd { fd: self.pidfd.as_raw_fd(), events: linux::POLLIN, revents: 0 };
            // SAFETY: un solo elemento escribible; el descriptor vive mientras `self`.
            match linux::check(unsafe { linux::poll(&mut fds, 1, ms) }) {
                Ok(n) => return Ok(n > 0),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }

    /// Lo mata sin avisar. Error si ya se habia recogido.
    pub fn kill(&self) -> io::Result<()> {
        let none = std::ptr::null::<u8>();
        // SAFETY: `pidfd_send_signal(pidfd, SIGKILL, NULL, 0)`.
        let r = unsafe { linux::syscall(linux::SYS_PIDFD_SEND_SIGNAL, self.pidfd.as_raw_fd(), linux::SIGKILL, none, 0u32) };
        if r == -1 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// Cambia el tope de memoria a `bytes` (mas el margen de las pilas), sin pasar del maximo con
    /// el que nacio.
    pub fn set_memory_limit(&self, bytes: u64) -> io::Result<()> {
        let cur = bytes.checked_add(STACK_MARGIN).filter(|&c| c <= self.data_ceiling);
        let cur = cur.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "el tope de memoria pasa de su maximo"))?;
        // Con el cerrojo puesto nadie lo recoge: el PID sigue siendo suyo.
        let end = self.end();
        if end.is_some() {
            return Err(io::Error::from_raw_os_error(linux::ESRCH));
        }
        // El duro no se toca: sin privilegios no se podria volver a subir.
        let mut old = k::rlimit64::default();
        let pid = u64::from(self.pid);
        // SAFETY: `old` es escribible; no hay limite nuevo.
        unsafe { sys::raw(k::SYS_PRLIMIT64, [pid, k::RLIMIT_DATA, 0, (&raw mut old) as u64, 0]) }.map_err(io::Error::from_raw_os_error)?;
        let new = k::rlimit64 { cur: cur.min(old.max), max: old.max };
        // SAFETY: `new` es legible; no se pide el anterior.
        unsafe { sys::raw(k::SYS_PRLIMIT64, [pid, k::RLIMIT_DATA, (&raw const new) as u64, 0, 0]) }.map_err(io::Error::from_raw_os_error)?;
        Ok(())
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        // Ya acabado, `kill` falla y `wait` da lo recogido.
        let _ = self.kill();
        let _ = self.wait(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::spawn_in;
    use crate::sys::exit;

    fn child(body: impl FnOnce()) -> Child {
        // SAFETY: los cuerpos de aqui solo hacen llamadas directas.
        let (pid, pidfd) = unsafe { spawn_in(0, body) }.unwrap();
        Child::new(pid, pidfd, STACK_MARGIN + (1 << 40))
    }

    #[test]
    fn an_exit_and_a_signal_are_told_apart() {
        let c = child(|| exit(3));
        assert_eq!(c.wait(None).unwrap(), Some(3));
        assert_eq!(c.wait(Some(Duration::ZERO)).unwrap(), Some(3), "se recuerda");
        assert!(c.kill().is_err());
        assert_eq!(c.set_memory_limit(1 << 20).unwrap_err().raw_os_error(), Some(linux::ESRCH));
        let c = child(|| std::thread::sleep(Duration::from_secs(600)));
        assert_eq!(c.wait(Some(Duration::from_millis(1))).unwrap(), None);
        assert_eq!(c.set_memory_limit(1 << 41).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        c.kill().unwrap();
        assert_eq!(c.wait(None).unwrap(), Some(SIGNALED + 9));
    }

    #[test]
    fn dropping_it_kills_and_reaps() {
        let c = child(|| std::thread::sleep(Duration::from_secs(600)));
        let pid = c.pid();
        drop(c);
        // Recogido: ni zombi queda.
        assert!(!std::path::Path::new(&format!("/proc/{pid}/status")).exists());
    }
}
