use sillar_sys::ipc::stream;
use sillar_wayland::fake::Files;
pub use sillar_wayland::fake::{Fake, Request};
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Basta para que las ventanas tengan teclado y, con el, el foco.
const KEYMAP: &[u8] = b"xkb_keymap {
xkb_keycodes \"k\" { minimum = 8; maximum = 255; <AC01> = 38; };
xkb_types \"t\" { type \"ONE_LEVEL\" { modifiers = none; level_name[Level1] = \"Any\"; }; };
xkb_compatibility \"c\" { };
xkb_symbols \"s\" { key <AC01> { [ a ] }; };
};\0";

/// Lo que tarda el siguiente fotograma: los avisos llegan al ritmo de una pantalla, no tan deprisa como
/// se piden.
const FRAME: Duration = Duration::from_millis(16);

/// Lo que el compositor vio en toda la conexion.
#[derive(Debug, Default)]
pub struct Seen {
    /// Lo que el cliente hizo mal segun el protocolo.
    pub violations: Vec<String>,
    /// Fotogramas entregados.
    pub presents: usize,
    pub windows_destroyed: usize,
    /// Los testigos con los que se pidio traer una ventana al frente.
    pub activations: Vec<String>,
    /// Lo ultimo que se vio de la primera ventana, `0x00RRGGBB`, y su tamano.
    pub screen: Vec<u32>,
    pub size: (u32, u32),
}

/// Un compositor para un cliente: hasta que este cierra.
pub struct Compositor {
    path: PathBuf,
    thread: JoinHandle<io::Result<Seen>>,
}

/// Los archivos del compositor de mentira: memoria anonima.
pub struct Memory;

/// Lo que una prueba hace en el compositor con lo pedido desde la vez anterior (`Fake::requests`).
pub type Script = Box<dyn FnMut(&mut Fake<Memory>) + Send>;

impl Files for Memory {
    type Fd = OwnedFd;

    fn file(&mut self, bytes: &[u8]) -> OwnedFd {
        // Si falla, el cliente recibe un archivo vacio y la prueba falla por lo que ve.
        stream::file(bytes).unwrap_or_else(|_| File::open("/dev/null").expect("/dev/null").into())
    }

    fn read(&mut self, fd: &OwnedFd, offset: usize, len: usize) -> Vec<u8> {
        let mut bytes = vec![0; len];
        if let Ok(file) = fd.try_clone() {
            let _ = File::from(file).read_exact_at(&mut bytes, offset as u64);
        }
        bytes
    }
}

impl Compositor {
    /// Escucha en `path`, que no debe existir.
    pub fn listen(path: &Path) -> io::Result<Compositor> {
        Compositor::scripted(path, &[], Box::new(|_| {}))
    }

    /// Como [`Compositor::listen`], ofreciendo ademas las extensiones `globals` (en su version 1) y
    /// con lo que haga `script`.
    pub fn scripted(path: &Path, globals: &'static [&'static str], script: Script) -> io::Result<Compositor> {
        let listener = UnixListener::bind(path)?;
        let thread = std::thread::spawn(move || {
            let (socket, _) = listener.accept()?;
            drop(listener);
            attend(&socket, globals, script)
        });
        Ok(Compositor { path: path.to_path_buf(), thread })
    }

    /// Lo visto, cuando el cliente ya ha terminado. Si no se conecto ninguno, sin fotogramas.
    pub fn finish(self) -> io::Result<Seen> {
        // Suelta la espera de quien nunca tuvo cliente; con uno, ya no escucha nadie.
        drop(UnixStream::connect(&self.path));
        self.thread.join().map_err(|_| io::Error::other("el compositor de mentira ha fallado"))?
    }
}

/// Atiende a todos los que lleguen, cada uno con su propio compositor. Solo vuelve si deja de poder aceptar.
pub fn serve(listener: &UnixListener) -> io::Result<()> {
    loop {
        let (socket, _) = listener.accept()?;
        std::thread::Builder::new().spawn(move || match attend(&socket, &[], Box::new(|_| {})) {
            Ok(seen) => seen.violations.iter().for_each(|v| eprintln!("sillar-compositor: el cliente incumple el protocolo: {v}")),
            Err(e) => eprintln!("sillar-compositor: {e}"),
        })?;
    }
}

fn attend(socket: &UnixStream, globals: &[&'static str], mut script: Script) -> io::Result<Seen> {
    socket.set_nonblocking(true)?;
    let mut fake = Fake::new(Memory);
    fake.act_as_desktop(KEYMAP);
    fake.globals.extend(globals.iter().map(|&name| (name, 1)));
    let (idle, _keep) = UnixStream::pair()?;
    let mut seen = Seen::default();
    let mut next_frame = Instant::now();
    loop {
        let timeout = fake.frame_wanted().then(|| next_frame.saturating_duration_since(Instant::now()));
        let (readable, ..) = stream::wait_stream(socket, false, &idle, &[], timeout)?;
        if readable {
            let mut buf = [0; 4096];
            let mut fds = Vec::new();
            match stream::receive_stream(socket, &mut buf, &mut fds) {
                Ok(0) => break,
                Ok(n) => fake.feed(&buf[..n], fds),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                // El cliente se fue con cosas sin leer.
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => break,
                Err(e) => return Err(e),
            }
        }
        if fake.frame_wanted() && Instant::now() >= next_frame {
            fake.frames();
            next_frame = Instant::now() + FRAME;
        }
        script(&mut fake);
        for request in fake.requests.drain(..) {
            match request {
                Request::Present { .. } => seen.presents += 1,
                Request::DestroyWindow => seen.windows_destroyed += 1,
                Request::Activate { token, .. } => seen.activations.push(token),
                _ => {}
            }
        }
        let (bytes, fds) = fake.take_output();
        if !send_all(socket, &idle, &bytes, &fds)? {
            break;
        }
    }
    if let Some(first) = fake.surfaces.first() {
        seen.screen = first.screen.as_chunks::<4>().0.iter().map(|p| u32::from_le_bytes(*p) & 0x00FF_FFFF).collect();
        seen.size = first.size;
    }
    seen.violations = std::mem::take(&mut fake.violations);
    Ok(seen)
}

/// `false` si el cliente ya no esta.
fn send_all(socket: &UnixStream, idle: &UnixStream, mut bytes: &[u8], mut fds: &[OwnedFd]) -> io::Result<bool> {
    while !bytes.is_empty() {
        let count = fds.len().min(stream::STREAM_SEND);
        match stream::send_stream(socket, bytes, &fds[..count]) {
            Ok(n) => (bytes, fds) = (&bytes[n..], &fds[count..]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                stream::wait_stream(socket, true, idle, &[], None)?;
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset) => return Ok(false),
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}
