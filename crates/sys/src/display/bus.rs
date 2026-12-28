//! El bus de sesion para las ventanas de Linux (`sillar_dbus`): el socket y, en un hilo propio, los ajustes del
//! escritorio que leen `is_dark`, `prefers_reduced_motion` y el bucle.

use crate::display::Wake;
use sillar_dbus::{Address, Appearance, Settings};
use sillar_sys_ffi::linux as libc;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

/// Lo que puede tardar el bus en cada lectura mientras se le pregunta desde su hilo (arrancar el portal cuesta).
const PATIENCE: Duration = Duration::from_secs(25);
/// Lo que espera el bucle, al crearse, a los primeros ajustes.
const FIRST: Duration = Duration::from_secs(1);

static DARK: AtomicBool = AtomicBool::new(false);
static REDUCED: AtomicBool = AtomicBool::new(false);

/// El escritorio pide tema oscuro. Falso si no se sabe.
pub(crate) fn dark() -> bool {
    DARK.load(Ordering::Acquire)
}

pub(crate) fn reduced_motion() -> bool {
    REDUCED.load(Ordering::Acquire)
}

/// El bus de sesion, con `patience` de plazo en cada lectura y escritura, y como quien identificarse.
pub(crate) fn connect(patience: Duration) -> io::Result<(UnixStream, u32)> {
    let variable = |name| std::env::var_os(name).map(OsString::into_vec);
    let (bus, dir) = (variable("DBUS_SESSION_BUS_ADDRESS"), variable("XDG_RUNTIME_DIR"));
    let missing = |why: String| io::Error::new(io::ErrorKind::Unsupported, format!("sin bus de sesion: {why}"));
    let mut failed = missing("no se sabe donde esta".into());
    for address in sillar_dbus::session_addresses(bus.as_deref(), dir.as_deref()) {
        let socket = match address {
            Address::Path(path) => UnixStream::connect(OsString::from_vec(path)),
            Address::Abstract(name) => SocketAddr::from_abstract_name(name).and_then(|a| UnixStream::connect_addr(&a)),
        };
        match socket {
            Ok(socket) => {
                socket.set_read_timeout(Some(patience))?;
                socket.set_write_timeout(Some(patience))?;
                return Ok((socket, libc::geteuid()));
            }
            Err(e) => failed = missing(e.to_string()),
        }
    }
    Err(failed)
}

/// El hilo que sigue los ajustes; al soltarlo se corta su conexion y acaba.
pub(crate) struct Watcher {
    socket: UnixStream,
    changed: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Watcher {
    /// `None` sin bus de sesion: se queda el tema claro.
    pub(crate) fn start(wake: Arc<Wake>) -> Option<Watcher> {
        let (socket, uid) = connect(PATIENCE).ok()?;
        let theirs = socket.try_clone().ok()?;
        let changed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&changed);
        let (first, ready) = mpsc::channel();
        let thread = std::thread::Builder::new().name("ajustes del escritorio".into()).spawn(move || watch(theirs, uid, &first, &flag, &wake)).ok()?;
        // Llegados a tiempo, quien crea el bucle ya los ve: no son un cambio.
        if ready.recv_timeout(FIRST).is_ok() {
            changed.store(false, Ordering::Release);
        }
        Some(Watcher { socket, changed, thread: Some(thread) })
    }

    /// El tema ha cambiado desde la ultima vez que se pregunto.
    pub(crate) fn take_change(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // Con ello acaba la lectura en la que este el hilo.
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn watch(socket: UnixStream, uid: u32, first: &mpsc::Sender<()>, changed: &AtomicBool, wake: &Wake) {
    let publish = |a: Appearance| {
        REDUCED.store(a.reduced_motion, Ordering::Release);
        if DARK.swap(a.dark, Ordering::AcqRel) != a.dark {
            changed.store(true, Ordering::Release);
            // Sin `pending`: no es un `Wake` de nadie. Si no cabe, el bucle ya tiene con que despertar.
            let _ = (&wake.write).write(&[0]);
        }
    };
    // Sin bus que conteste o sin portal queda lo de siempre.
    let Ok(mut settings) = Settings::open(socket, uid) else { return };
    publish(settings.appearance());
    let _ = first.send(());
    if settings.conn_mut().stream().set_read_timeout(None).is_err() {
        return;
    }
    while let Ok(appearance) = settings.changed() {
        publish(appearance);
    }
}
