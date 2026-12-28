//! Linux: el socket por el que un proceso del usuario le pasa datos al bucle de otro (el segundo arranque
//! del navegador). Vive en `XDG_RUNTIME_DIR`, que ha de ser del usuario y cerrada a los demas; los dos
//! extremos comprueban quien es el otro. Lo que llega es dato ajeno, con tope y validado.
//!
//! Mensaje: `SLL1`, largo del testigo de activacion (`u16`), largo de los datos (`u32`), los dos. Se contesta
//! con un byte cuando el bucle lo ha recogido: un bucle colgado no contesta.

use sillar_sys_ffi::linux as libc;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};

const MAGIC: &[u8; 4] = b"SLL1";
const HEADER: usize = 10;
/// Bytes del testigo de activacion, como mucho.
const MAX_TOKEN: usize = 1024;
/// Lo que tiene quien envia para mandar su mensaje entero.
const READ_PATIENCE: Duration = Duration::from_secs(5);
/// Lo que se le espera al bucle antes de soltar a quien envia. Mas que su propio plazo, para que sea el
/// quien vea que no contesta.
const TAKE_PATIENCE: Duration = Duration::from_secs(120);

/// Un mensaje recibido. Quien lo recoge llama a [`Incoming::taken`].
pub(crate) struct Incoming {
    pub(crate) data: Vec<u8>,
    /// El testigo de `xdg-activation-v1` con el que llego, si traia.
    pub(crate) token: Option<String>,
    answer: SyncSender<()>,
}

impl Incoming {
    pub(crate) fn taken(&self) {
        let _ = self.answer.try_send(());
    }
}

/// Mientras viva, el socket esta abierto; al soltarlo desaparece y quien envie recibe un error.
pub(crate) struct Listener {
    path: PathBuf,
    stop: Arc<AtomicBool>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Saca al hilo de su espera; sin esperarlo, que puede estar esperando a quien nos suelta.
        let _ = UnixStream::connect(&self.path);
        let _ = std::fs::remove_file(&self.path);
    }
}

fn refused(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, why.to_string())
}

/// La ruta del socket de `name` en `runtime`, si la carpeta es del usuario y de nadie mas.
fn socket_in(runtime: Option<PathBuf>, name: &str) -> io::Result<PathBuf> {
    let dir = runtime.filter(|d| d.is_absolute()).ok_or_else(|| refused("sin XDG_RUNTIME_DIR"))?;
    let meta = std::fs::symlink_metadata(&dir)?;
    if !meta.is_dir() || meta.uid() != libc::geteuid() || meta.mode() & 0o077 != 0 {
        return Err(refused("XDG_RUNTIME_DIR no es una carpeta solo del usuario (0700)"));
    }
    if name.is_empty() || name.len() > 64 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(dir.join(format!("{name}.socket")))
}

fn socket_path(name: &str) -> io::Result<PathBuf> {
    socket_in(std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from), name)
}

/// Quien esta al otro lado: `(pid, uid)` que apunto el nucleo al conectar.
fn peer(socket: &UnixStream) -> io::Result<(u32, u32)> {
    const SO_PEERCRED: i32 = 17;
    /// `struct ucred`.
    #[repr(C)]
    #[derive(Default)]
    struct Credentials {
        pid: i32,
        uid: u32,
        gid: u32,
    }
    let mut c = Credentials::default();
    let mut len = size_of::<Credentials>() as u32;
    // SAFETY: descriptor vivo mientras dura el prestamo; `c` y `len` son locales y `len` dice el tamano de `c`.
    libc::check(unsafe { libc::getsockopt(socket.as_raw_fd(), libc::SOL_SOCKET, SO_PEERCRED, (&raw mut c).cast(), &raw mut len) })?;
    let pid = u32::try_from(c.pid).ok().filter(|_| len as usize == size_of::<Credentials>());
    Ok((pid.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?, c.uid))
}

fn same_user(socket: &UnixStream) -> io::Result<u32> {
    match peer(socket)? {
        (pid, uid) if uid == libc::geteuid() => Ok(pid),
        _ => Err(io::Error::new(io::ErrorKind::PermissionDenied, "el otro extremo es de otro usuario")),
    }
}

/// El testigo de activacion que se admite: texto corto y sin caracteres de control.
fn valid_token(token: &str) -> bool {
    !token.is_empty() && token.len() <= MAX_TOKEN && !token.chars().any(char::is_control)
}

/// Escucha con `name`. Solo quien tiene el nombre tomado para si debe llamarla: un socket que hubiera se
/// sustituye. `deliver` corre en un hilo propio; `false`: el bucle ya no esta.
pub(crate) fn listen(name: &str, max: usize, deliver: impl FnMut(Incoming) -> bool + Send + 'static) -> io::Result<Listener> {
    listen_at(socket_path(name)?, max, deliver)
}

fn listen_at(path: PathBuf, max: usize, mut deliver: impl FnMut(Incoming) -> bool + Send + 'static) -> io::Result<Listener> {
    // El de un proceso que murio sin borrarlo.
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    std::thread::Builder::new().name("otros arranques".into()).spawn(move || {
        for socket in listener.incoming() {
            if stopped.load(Ordering::Acquire) {
                return;
            }
            // De uno en uno y con plazo: ninguno deja memoria ni hilos pendientes.
            let Ok(mut socket) = socket else { continue };
            let Ok((data, token)) = same_user(&socket).and_then(|_| receive(&mut socket, max)) else { continue };
            let (answer, taken) = sync_channel(1);
            if deliver(Incoming { data, token, answer }) && wait_taken(&taken, &stopped) {
                let _ = socket.write_all(&[1]);
            }
        }
    })?;
    Ok(Listener { path, stop })
}

fn wait_taken(taken: &Receiver<()>, stopped: &AtomicBool) -> bool {
    let end = Instant::now() + TAKE_PATIENCE;
    while !stopped.load(Ordering::Acquire) && Instant::now() < end {
        match taken.recv_timeout(Duration::from_millis(100)) {
            Ok(()) => return true,
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
    false
}

fn read_by(socket: &mut UnixStream, mut buf: &mut [u8], end: Instant) -> io::Result<()> {
    while !buf.is_empty() {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        socket.set_read_timeout(Some(left))?;
        match socket.read(buf) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => buf = &mut buf[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Un mensaje de como mucho `max` bytes de datos. No se reserva nada antes de mirar los largos.
fn receive(socket: &mut UnixStream, max: usize) -> io::Result<(Vec<u8>, Option<String>)> {
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    let end = Instant::now() + READ_PATIENCE;
    let mut head = [0; HEADER];
    read_by(socket, &mut head, end)?;
    let token_len = usize::from(u16::from_le_bytes([head[4], head[5]]));
    let data_len = u32::from_le_bytes([head[6], head[7], head[8], head[9]]) as usize;
    if &head[..4] != MAGIC || token_len > MAX_TOKEN || data_len > max {
        return Err(bad());
    }
    let mut token = vec![0; token_len];
    read_by(socket, &mut token, end)?;
    let token = String::from_utf8(token).map_err(|_| bad())?;
    if !token.is_empty() && !valid_token(&token) {
        return Err(bad());
    }
    let mut data = vec![0; data_len];
    read_by(socket, &mut data, end)?;
    Ok((data, (!token.is_empty()).then_some(token)))
}

fn connect(path: &Path) -> io::Result<(UnixStream, u32)> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.file_type().is_socket() || meta.uid() != libc::geteuid() {
        return Err(refused("lo que hay en el sitio del socket no es nuestro"));
    }
    let socket = UnixStream::connect(path)?;
    let pid = same_user(&socket)?;
    Ok((socket, pid))
}

/// Envia `data` a quien escucha con `name`, con el testigo de activacion con el que arranco este proceso, y
/// espera `wait` a que lo recoja. `NotFound` o `ConnectionRefused`: nadie escucha. `TimedOut`: no contesta.
pub(crate) fn send(name: &str, data: &[u8], wait: Duration) -> io::Result<()> {
    let token = std::env::var("XDG_ACTIVATION_TOKEN").ok().filter(|t| valid_token(t));
    send_to(&socket_path(name)?, data, token.as_deref(), wait)
}

fn send_to(path: &Path, data: &[u8], token: Option<&str>, wait: Duration) -> io::Result<()> {
    let (mut socket, _) = connect(path)?;
    let token = token.unwrap_or_default().as_bytes();
    let too_long = || io::Error::from(io::ErrorKind::InvalidInput);
    let mut message = MAGIC.to_vec();
    message.extend_from_slice(&u16::try_from(token.len()).map_err(|_| too_long())?.to_le_bytes());
    message.extend_from_slice(&u32::try_from(data.len()).map_err(|_| too_long())?.to_le_bytes());
    message.extend_from_slice(token);
    message.extend_from_slice(data);
    socket.set_read_timeout(Some(wait.max(Duration::from_millis(1))))?;
    socket.set_write_timeout(Some(wait.max(Duration::from_millis(1))))?;
    let slow = |e: io::Error| match e.kind() {
        io::ErrorKind::WouldBlock => io::Error::new(io::ErrorKind::TimedOut, "no contesta"),
        _ => e,
    };
    socket.write_all(&message).map_err(slow)?;
    let mut answer = [0];
    match socket.read(&mut answer).map_err(slow)? {
        1 if answer[0] == 1 => Ok(()),
        _ => Err(io::Error::new(io::ErrorKind::ConnectionRefused, "no se ha aceptado el mensaje")),
    }
}

/// El proceso que escucha con `name`.
pub(crate) fn owner(name: &str) -> io::Result<u32> {
    Ok(connect(&socket_path(name)?)?.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::DirBuilderExt;
    use std::sync::mpsc::channel;

    fn folder(tag: &str, mode: u32) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sillar-bucles-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::DirBuilder::new().mode(mode).create(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();
        dir
    }

    #[test]
    fn only_a_folder_of_the_user_alone_holds_the_socket() {
        for (mode, ok) in [(0o700, true), (0o750, false), (0o707, false)] {
            let dir = folder("modo", mode);
            assert_eq!(socket_in(Some(dir.clone()), "a.b").is_ok(), ok, "{mode:o}");
            std::fs::remove_dir_all(&dir).unwrap();
        }
        let dir = folder("nombre", 0o700);
        for bad in ["", "a/b", "../x", &"x".repeat(65)] {
            assert!(socket_in(Some(dir.clone()), bad).is_err(), "{bad}");
        }
        // Un enlace a una carpeta buena no vale: se mira lo que hay en la ruta.
        let link = dir.with_extension("enlace");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert!(socket_in(Some(link.clone()), "a").is_err());
        assert!(socket_in(Some(PathBuf::from("relativa")), "a").is_err() && socket_in(None, "a").is_err());
        std::fs::remove_file(link).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_message_arrives_with_its_token_and_is_answered_when_taken() {
        let dir = folder("ida", 0o700);
        let path = dir.join("s");
        // Lo que dejo uno que murio sin borrarlo no estorba.
        drop(UnixListener::bind(&path).unwrap());
        let (tx, rx) = channel();
        let listener = listen_at(path.clone(), 64, move |m| tx.send(m).is_ok()).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        for token in [None, Some("testigo-1_TIME2")] {
            let sender = {
                let path = path.clone();
                std::thread::spawn(move || send_to(&path, b"hola", token, Duration::from_secs(60)))
            };
            let got = rx.recv_timeout(Duration::from_secs(60)).unwrap();
            assert_eq!((got.data.as_slice(), got.token.as_deref()), (&b"hola"[..], token));
            assert!(!sender.is_finished(), "no se contesta hasta que se recoge");
            got.taken();
            sender.join().unwrap().unwrap();
        }
        let (other, pid) = connect(&path).unwrap();
        assert_eq!(pid, std::process::id());
        drop(other);
        drop(listener);
        assert_eq!(send_to(&path, b"x", None, Duration::from_secs(60)).unwrap_err().kind(), io::ErrorKind::NotFound);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_loop_that_takes_nothing_is_seen_as_hung() {
        let dir = folder("colgado", 0o700);
        let path = dir.join("s");
        let (tx, rx) = channel();
        let _listener = listen_at(path.clone(), 64, move |m| tx.send(m).is_ok()).unwrap();
        let error = send_to(&path, b"hola", None, Duration::from_millis(200)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        drop(rx);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hostile_messages_are_dropped_and_the_next_one_arrives() {
        let dir = folder("hostil", 0o700);
        let path = dir.join("s");
        let (tx, rx) = channel();
        let _listener = listen_at(path.clone(), 8, move |m: Incoming| {
            m.taken();
            tx.send(m.data.clone()).is_ok()
        })
        .unwrap();
        let header = |magic: &[u8; 4], token: u16, data: u32| [magic.as_slice(), &token.to_le_bytes(), &data.to_le_bytes()].concat();
        let bad = [
            b"".to_vec(),
            b"basura que no es".to_vec(),
            header(b"SLL0", 0, 0),
            header(MAGIC, u16::MAX, 0),
            header(MAGIC, 0, u32::MAX),
            header(MAGIC, 0, 9),
            [header(MAGIC, 1, 0), vec![0x07]].concat(),
            [header(MAGIC, 2, 0), vec![0xFF, 0xFE]].concat(),
            [header(MAGIC, 0, 8), b"a medias".to_vec()[..3].to_vec()].concat(),
        ];
        for message in bad {
            let (mut socket, _) = connect(&path).unwrap();
            let _ = socket.write_all(&message);
            let _ = socket.shutdown(std::net::Shutdown::Write);
            let mut rest = Vec::new();
            let _ = socket.read_to_end(&mut rest);
            assert_eq!(rest, b"", "{message:?}");
        }
        send_to(&path, b"12345678", None, Duration::from_secs(60)).unwrap();
        assert_eq!(rx.try_recv().unwrap(), b"12345678");
        assert!(rx.try_recv().is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
