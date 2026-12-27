//! El canal en Linux: un `socketpair` de flujo. Las esperas son `poll` por tramos sobre el unico
//! descriptor de cada sentido y el cierre es `shutdown`, que despierta a los dos.
//!
//! El socket no tiene nombre: nadie mas puede conectarse a el. Las escrituras llevan
//! `MSG_NOSIGNAL`, asi que un extremo muerto es un error y no una senal.

use super::{Channel, IpcError, Limits, wait_running};
use sillar_sys_ffi::linux as libc;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Lo mas que cabe en la cabecera de una trama: el bit alto queda para las tramas del sistema.
pub(super) const MAX_MESSAGE: usize = i32::MAX as usize;

/// En Linux cada sentido espera sobre el propio socket.
pub(super) struct Waiter;

impl Waiter {
    pub(super) fn new() -> io::Result<Waiter> {
        Ok(Waiter)
    }
}

/// Un extremo del par de sockets.
pub(super) struct Pipe {
    socket: UnixStream,
    stopped: AtomicBool,
}

/// Dos extremos conectados (`AF_UNIX`, `SOCK_STREAM`, `SOCK_CLOEXEC`).
pub(super) fn pair() -> io::Result<(Pipe, Pipe)> {
    let (a, b) = UnixStream::pair()?;
    Ok((Pipe::new(a), Pipe::new(b)))
}

impl Channel {
    /// Para lanzar un proceso: el extremo de este y el descriptor que hereda el hijo.
    pub fn for_child(limits: Limits) -> io::Result<(Channel, OwnedFd)> {
        let (mine, theirs) = UnixStream::pair()?;
        Ok((Channel::new(Pipe::new(mine), limits)?, theirs.into()))
    }

    /// El extremo que un hijo recibio de quien lo lanzo.
    pub fn from_inherited(socket: OwnedFd, limits: Limits) -> io::Result<Channel> {
        Channel::new(Pipe::new(socket.into()), limits)
    }
}

/// El error de un extremo muerto o el que diga el sistema.
fn map_io(e: io::Error) -> IpcError {
    match e.kind() {
        io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset => IpcError::Disconnected,
        _ => IpcError::Io(e),
    }
}

impl Pipe {
    fn new(socket: UnixStream) -> Pipe {
        Pipe { socket, stopped: AtomicBool::new(false) }
    }

    /// El error de una operacion: tras [`Pipe::stop`], que se cerro este extremo.
    fn failed(&self, e: IpcError) -> IpcError {
        if self.stopped.load(Ordering::Acquire) { IpcError::Closed } else { e }
    }

    /// Espera a poder hacer `events`, como mucho `timeout` de este proceso en marcha.
    fn wait(&self, events: i16, timeout: Option<Duration>) -> Result<(), IpcError> {
        let fd = self.socket.as_raw_fd();
        // `None`: se cumplio el tramo sin novedad. Una senal no lo acorta ni lo alarga.
        let poll = |slice: Option<Duration>| {
            let until = slice.map(|d| Instant::now() + d);
            loop {
                let ms = match until {
                    None => -1,
                    Some(u) => i32::try_from(u.saturating_duration_since(Instant::now()).as_nanos().div_ceil(1_000_000)).unwrap_or(i32::MAX),
                };
                let mut fds = libc::pollfd { fd, events, revents: 0 };
                // SAFETY: un solo elemento escribible; el descriptor vive mientras `self`.
                match libc::check(unsafe { libc::poll(&mut fds, 1, ms) }) {
                    Ok(0) => return None,
                    Ok(_) => return Some(Ok(())),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Some(Err(IpcError::Io(e))),
                }
            }
        };
        let ready = match timeout {
            None => poll(None),
            Some(limit) => wait_running(limit, Instant::now, |slice| poll(Some(slice))),
        };
        ready.unwrap_or(Err(IpcError::TimedOut))
    }

    /// Repite `call` (que no bloquea) hasta que mueva algo o falle, esperando entre intentos.
    fn retry(&self, events: i16, timeout: Option<Duration>, mut call: impl FnMut(i32) -> isize) -> Result<usize, IpcError> {
        loop {
            if let Ok(n) = usize::try_from(call(self.socket.as_raw_fd())) {
                return Ok(n);
            }
            let e = io::Error::last_os_error();
            match e.kind() {
                io::ErrorKind::Interrupted => {}
                io::ErrorKind::WouldBlock => self.wait(events, timeout)?,
                _ => return Err(map_io(e)),
            }
        }
    }

    /// Lee lo que haya, hasta `buf.len()` bytes. El otro extremo cerrado es `Disconnected`.
    pub(super) fn read(&self, _: &mut Waiter, buf: &mut [u8], timeout: Option<Duration>) -> Result<usize, IpcError> {
        // SAFETY: `buf` es escribible durante su longitud.
        let r = self.retry(libc::POLLIN, timeout, |fd| unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) });
        match r {
            Ok(0) if !buf.is_empty() => Err(self.failed(IpcError::Disconnected)),
            r => r.map_err(|e| self.failed(e)),
        }
    }

    pub(super) fn write(&self, _: &mut Waiter, buf: &[u8], timeout: Option<Duration>) -> Result<usize, IpcError> {
        // SAFETY: `buf` es legible durante su longitud.
        let r = self.retry(libc::POLLOUT, timeout, |fd| unsafe { libc::send(fd, buf.as_ptr().cast(), buf.len(), libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL) });
        r.map_err(|e| self.failed(e))
    }

    /// Despierta las operaciones en curso y cierra las que vengan.
    pub(super) fn stop(&self) {
        // Antes que el cierre: lo que este despierte tiene que ver que fue pedido.
        self.stopped.store(true, Ordering::Release);
        // Solo falla si el otro extremo ya no esta, y entonces no queda nadie esperando.
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
    }
}
