//! El canal en Linux: un `socketpair` de flujo. Las esperas son `poll` por tramos sobre el unico
//! descriptor de cada sentido y el cierre es `shutdown`, que despierta a los dos.
//!
//! El socket no tiene nombre: nadie mas puede conectarse a el. Las escrituras llevan
//! `MSG_NOSIGNAL`, asi que un extremo muerto es un error y no una senal.
//!
//! Los dos extremos no son iguales: el del navegador manda descriptores (`SCM_RIGHTS`) en tramas
//! propias y no recibe ninguno, y el del hijo los recibe y no manda. El navegador lee sin bufer de
//! control, asi que el nucleo no llega a instalar los que un hijo le mande y solo lo avisa.

use super::super::handoff::{Inbox, Outbox};
use super::super::shm::{Peer, linux};
use super::{AsyncChannel, Channel, IpcError, Limits, wait_running};
use sillar_sys_ffi::linux as libc;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Lo mas que cabe en la cabecera de una trama: el bit alto queda para las tramas del sistema.
pub(super) const MAX_MESSAGE: usize = i32::MAX as usize;

/// Bit de la cabecera de una trama de descriptores: el resto es la longitud de sus fichas (8 bytes
/// por ficha, con un descriptor cada una).
const DESCRIPTORS: u32 = 1 << 31;
/// Descriptores por trama.
const BATCH: usize = 16;
/// Palabras de un bufer de control: la cabecera (dos) y [`BATCH`] descriptores de 4 bytes.
const CONTROL: usize = 2 + BATCH / 2;

/// En Linux cada sentido espera sobre el propio socket; el de lectura guarda ademas los
/// descriptores llegados cuya trama aun no se ha leido.
pub(super) struct Waiter {
    arrived: Vec<OwnedFd>,
}

impl Waiter {
    pub(super) fn new() -> io::Result<Waiter> {
        Ok(Waiter { arrived: Vec::new() })
    }
}

/// Quien es este extremo.
enum End {
    Browser(Arc<Outbox>),
    Child(Inbox),
}

/// Un extremo del par de sockets.
pub(super) struct Pipe {
    socket: UnixStream,
    stopped: AtomicBool,
    end: End,
}

/// Sin canal no queda por donde mandar lo compartido, aunque alguien guarde [`ChildPeer`].
impl Drop for Pipe {
    fn drop(&mut self) {
        if let End::Browser(outbox) = &self.end {
            outbox.close();
        }
    }
}

/// Dos extremos conectados (`AF_UNIX`, `SOCK_STREAM`, `SOCK_CLOEXEC`): el primero es el del
/// navegador y el segundo el del hijo.
pub(super) fn pair() -> io::Result<(Pipe, Pipe)> {
    let (a, b) = UnixStream::pair()?;
    Ok((Pipe::new(a, End::browser()), Pipe::new(b, End::Child(Inbox::new()))))
}

impl End {
    fn browser() -> End {
        End::Browser(Arc::new(Outbox::new()))
    }
}

/// El hijo del otro extremo, para quien lo guarda aparte del canal (el proceso lanzado). Tras
/// cerrarse el canal, compartir con el da error.
#[derive(Debug)]
pub(crate) struct ChildPeer(Arc<Outbox>);

impl ChildPeer {
    pub(crate) fn peer(&self) -> Peer<'_> {
        Peer(linux::PeerProcess::Child(&self.0))
    }
}

impl Channel {
    /// Para lanzar un proceso: el extremo del navegador y el descriptor que hereda el hijo.
    pub fn for_child(limits: Limits) -> io::Result<(Channel, OwnedFd)> {
        let (mine, theirs) = UnixStream::pair()?;
        Ok((Channel::new(Pipe::new(mine, End::browser()), limits)?, theirs.into()))
    }

    /// [`Channel::for_child`], con el hijo aparte.
    pub(crate) fn for_sandbox(limits: Limits) -> io::Result<(Channel, OwnedFd, ChildPeer)> {
        let outbox = Arc::new(Outbox::new());
        let (mine, theirs) = UnixStream::pair()?;
        Ok((Channel::new(Pipe::new(mine, End::Browser(outbox.clone())), limits)?, theirs.into(), ChildPeer(outbox)))
    }

    /// El extremo que un hijo recibio de quien lo lanzo.
    pub fn from_inherited(socket: OwnedFd, limits: Limits) -> io::Result<Channel> {
        Channel::new(Pipe::new(socket.into(), End::Child(Inbox::new())), limits)
    }

    /// El proceso del otro extremo, para compartir regiones con el. Solo vale en el extremo del
    /// navegador: desde un hijo, compartir da error.
    pub fn peer(&self) -> Peer<'_> {
        Peer(match &self.inner.pipe.end {
            End::Browser(outbox) => linux::PeerProcess::Child(outbox),
            End::Child(_) => linux::PeerProcess::Browser,
        })
    }
}

impl AsyncChannel {
    /// Como [`Channel::peer`].
    pub fn peer(&self) -> Peer<'_> {
        self.chan.peer()
    }
}

/// El otro extremo ha hecho algo que el protocolo no permite.
fn violation(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// El error de un extremo muerto o el que diga el sistema.
fn map_io(e: io::Error) -> IpcError {
    match e.kind() {
        io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset => IpcError::Disconnected,
        _ => IpcError::Io(e),
    }
}

impl Pipe {
    fn new(socket: UnixStream, end: End) -> Pipe {
        Pipe { socket, stopped: AtomicBool::new(false), end }
    }

    /// Corta el canal por lo que el otro extremo ha hecho mal.
    fn cut(&self, what: &'static str) -> IpcError {
        if let End::Browser(outbox) = &self.end {
            outbox.close();
        }
        // Solo falla si el otro extremo ya no esta.
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
        IpcError::Io(violation(what))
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
    pub(super) fn read(&self, w: &mut Waiter, buf: &mut [u8], timeout: Option<Duration>) -> Result<usize, IpcError> {
        let child = matches!(self.end, End::Child(_));
        let mut cut = false;
        let r = self.retry(libc::POLLIN, timeout, |fd| receive::<CONTROL>(fd, buf, child.then_some(&mut w.arrived), &mut cut));
        if cut {
            return Err(self.cut(if child { "mas descriptores de los que caben" } else { "un hijo ha mandado descriptores" }));
        }
        if w.arrived.len() > BATCH {
            return Err(self.cut("descriptores fuera de su trama"));
        }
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

    /// Manda, en tramas de descriptores, lo compartido desde la ultima vez.
    pub(super) fn flush(&self, w: &mut Waiter, timeout: Option<Duration>) -> Result<(), IpcError> {
        let End::Browser(outbox) = &self.end else { return Ok(()) };
        for batch in outbox.take().chunks(BATCH) {
            let mut frame = (DESCRIPTORS | (batch.len() * 8) as u32).to_le_bytes().to_vec();
            batch.iter().for_each(|(token, _)| frame.extend_from_slice(&token.to_le_bytes()));
            let (control, used) = rights(batch.iter().map(|(_, fd)| fd.as_raw_fd()));
            let sent = self.retry(libc::POLLOUT, timeout, |fd| send_descriptors(fd, &frame, &control, used));
            let mut done = sent.map_err(|e| self.failed(e))?;
            // Los descriptores van con el primer byte; lo que falte, como datos.
            while done < frame.len() {
                done += self.write(w, &frame[done..], timeout)?;
            }
        }
        Ok(())
    }

    /// Si `header` abre una trama de descriptores, la recibe entera y guarda lo que trae. Solo lo es
    /// con el bit alto y la longitud de unas fichas; cualquier otra cabecera con ese bit es la de un
    /// mensaje demasiado largo.
    pub(super) fn own_frame(&self, w: &mut Waiter, header: u32, timeout: Option<Duration>) -> Result<bool, IpcError> {
        let len = (header & !DESCRIPTORS) as usize;
        if header & DESCRIPTORS == 0 || len == 0 || len > 8 * BATCH || !len.is_multiple_of(8) {
            return if w.arrived.is_empty() { Ok(false) } else { Err(self.cut("descriptores fuera de su trama")) };
        }
        let End::Child(inbox) = &self.end else { return Err(self.cut("un hijo ha mandado una trama de descriptores")) };
        let mut tokens = [0u8; 8 * BATCH];
        let mut done = 0;
        while done < len {
            done += self.read(w, &mut tokens[done..len], timeout).map_err(|e| match e {
                IpcError::Disconnected => IpcError::Truncated,
                e => e,
            })?;
        }
        if w.arrived.len() != len / 8 {
            return Err(self.cut("la trama no trae los descriptores que dice"));
        }
        for (token, fd) in tokens[..len].as_chunks::<8>().0.iter().zip(w.arrived.drain(..)) {
            inbox.put(u64::from_le_bytes(*token), fd).map_err(|what| self.cut(what))?;
        }
        Ok(true)
    }

    /// Despierta las operaciones en curso y cierra las que vengan.
    pub(super) fn stop(&self) {
        // Antes que el cierre: lo que este despierte tiene que ver que fue pedido.
        self.stopped.store(true, Ordering::Release);
        if let End::Browser(outbox) = &self.end {
            outbox.close();
        }
        // Solo falla si el otro extremo ya no esta, y entonces no queda nadie esperando.
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
    }
}

/// `recvmsg` sin bloquear. Con `arrived`, con sitio para los descriptores, que se apuntan todos ahi
/// (lo que sobre se cierra al soltarlos). Sin el, sin bufer de control: el nucleo no instala ninguno.
/// `cut`: venian descriptores que no han cabido.
fn receive<const WORDS: usize>(fd: i32, buf: &mut [u8], arrived: Option<&mut Vec<OwnedFd>>, cut: &mut bool) -> isize {
    let mut iov = libc::iovec { iov_base: buf.as_mut_ptr().cast(), iov_len: buf.len() };
    let mut control = [0u64; WORDS];
    let mut msg = libc::msghdr { msg_iov: &mut iov, msg_iovlen: 1, ..libc::msghdr::default() };
    if arrived.is_some() {
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = size_of_val(&control);
    }
    // SAFETY: `msg` apunta a `iov`, que describe `buf`, y a `control` (o a nada); todos viven aqui.
    let n = unsafe { libc::recvmsg(fd, &mut msg, libc::MSG_DONTWAIT | libc::MSG_CMSG_CLOEXEC) };
    if n < 0 {
        return n;
    }
    *cut = msg.msg_flags & libc::MSG_CTRUNC != 0;
    let Some(arrived) = arrived else { return n };
    // Todas las cabeceras y todos los descriptores de cada una: el relleno del bufer puede dejar
    // entrar mas de los que se pidieron.
    let words = (msg.msg_controllen / 8).min(WORDS);
    let mut at = 0;
    while at + 2 <= words {
        let len = control[at] as usize;
        if len < 16 || len > (words - at) * 8 {
            break;
        }
        if control[at + 1] == libc::SOL_SOCKET as u64 | (libc::SCM_RIGHTS as u64) << 32 {
            for i in 0..(len - 16) / 4 {
                let raw = (control[at + 2 + i / 2] >> (32 * (i % 2))) as u32 as i32;
                // SAFETY: el nucleo acaba de instalar este descriptor para quien llama a `recvmsg`.
                arrived.push(unsafe { OwnedFd::from_raw_fd(raw) });
            }
        }
        at += len.div_ceil(8);
    }
    n
}

/// El bufer de control que lleva estos descriptores (hasta [`BATCH`]) y lo que ocupa.
fn rights(fds: impl ExactSizeIterator<Item = i32>) -> ([u64; CONTROL], usize) {
    let mut control = [0u64; CONTROL];
    let n = fds.len().min(BATCH);
    if n == 0 {
        return (control, 0);
    }
    // `struct cmsghdr`: longitud (8 bytes), nivel y tipo (4 y 4), y detras los descriptores.
    control[0] = (16 + 4 * n) as u64;
    control[1] = libc::SOL_SOCKET as u64 | (libc::SCM_RIGHTS as u64) << 32;
    for (i, fd) in fds.take(n).enumerate() {
        control[2 + i / 2] |= u64::from(fd as u32) << (32 * (i % 2));
    }
    (control, 16 + (4 * n).next_multiple_of(8))
}

fn send_descriptors(fd: i32, data: &[u8], control: &[u64; CONTROL], used: usize) -> isize {
    // `sendmsg` no escribe en los buferes: los punteros mutables solo satisfacen la estructura.
    let mut iov = libc::iovec { iov_base: data.as_ptr().cast_mut().cast(), iov_len: data.len() };
    let msg = libc::msghdr {
        msg_iov: &mut iov,
        msg_iovlen: 1,
        msg_control: control.as_ptr().cast_mut().cast(),
        msg_controllen: used.min(size_of_val(control)),
        ..libc::msghdr::default()
    };
    // SAFETY: `msg` apunta a datos y control que viven durante la llamada.
    unsafe { libc::sendmsg(fd, &msg, libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL) }
}

// Lo que necesita un protocolo ajeno sobre un socket de flujo (el del compositor): bytes y descriptores
// en los dos sentidos, sin tramas, y una espera sobre ese socket y el aviso de despertar.

/// Descriptores que se mandan de una vez, como mucho.
pub(crate) const STREAM_SEND: usize = BATCH;
/// Sitio para los de una lectura: el otro extremo puede juntar mas de los que aqui se mandan.
const STREAM_CONTROL: usize = 2 + 32 / 2;

/// Escribe sin esperar. Los descriptores (hasta [`STREAM_SEND`]) van con el primer byte.
pub(crate) fn send_stream(socket: &UnixStream, data: &[u8], fds: &[OwnedFd]) -> io::Result<usize> {
    let (control, used) = rights(fds.iter().map(AsRawFd::as_raw_fd));
    usize::try_from(send_descriptors(socket.as_raw_fd(), data, &control, used)).map_err(|_| io::Error::last_os_error())
}

/// Lee sin esperar y apunta en `arrived` los descriptores que vengan. Si no han cabido todos, es un error.
pub(crate) fn receive_stream(socket: &UnixStream, buf: &mut [u8], arrived: &mut Vec<OwnedFd>) -> io::Result<usize> {
    let mut cut = false;
    let n = receive::<STREAM_CONTROL>(socket.as_raw_fd(), buf, Some(arrived), &mut cut);
    let n = usize::try_from(n).map_err(|_| io::Error::last_os_error())?;
    if cut {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "han llegado mas descriptores de los que caben"));
    }
    Ok(n)
}

/// Que un descriptor recibido o una tuberia propia no dejen esperando.
pub(crate) fn set_nonblocking(fd: &OwnedFd) -> io::Result<()> {
    // SAFETY: `fcntl` sobre un descriptor vivo, sin punteros.
    let flags = libc::check(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) })?;
    // SAFETY: como el anterior; el argumento es un entero.
    libc::check(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK as i32) }).map(drop)
}

/// Espera a que haya algo que leer en `socket` o en `wake`, a que `socket` admita escritura (si `write`), a
/// que se mueva alguna de `others` (descriptor y si es para escribir) o a que pase `timeout`. Dice que:
/// (leer, escribir, despertar). Un corte cuenta como algo que leer.
pub(crate) fn wait_stream(
    socket: &UnixStream,
    write: bool,
    wake: &UnixStream,
    others: &[(i32, bool)],
    timeout: Option<Duration>,
) -> io::Result<(bool, bool, bool)> {
    let ms = timeout.map_or(-1, |t| i32::try_from(t.as_nanos().div_ceil(1_000_000)).unwrap_or(i32::MAX));
    let events = if write { libc::POLLIN | libc::POLLOUT } else { libc::POLLIN };
    let mut fds = vec![libc::pollfd { fd: socket.as_raw_fd(), events, revents: 0 }, libc::pollfd { fd: wake.as_raw_fd(), events: libc::POLLIN, revents: 0 }];
    fds.extend(others.iter().map(|&(fd, write)| libc::pollfd { fd, events: if write { libc::POLLOUT } else { libc::POLLIN }, revents: 0 }));
    // SAFETY: tantos elementos escribibles como se dicen; uno con un descriptor ya cerrado solo se marca.
    match libc::check(unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as u64, ms) }) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok((false, false, false)),
        Err(e) => return Err(e),
    }
    let (socket, wake) = (fds[0].revents, fds[1].revents);
    Ok((socket & !libc::POLLOUT != 0, socket & libc::POLLOUT != 0, wake != 0))
}
