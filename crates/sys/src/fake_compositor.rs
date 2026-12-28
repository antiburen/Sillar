//! Solo para pruebas (caracteristica `pruebas`): el compositor de mentira de `sillar-wayland`
//! atendiendo en un socket con nombre, para las pruebas que lanzan el programa entero. Atiende a un
//! cliente, hasta que este cierra.

use crate::ipc::{self, SharedMemory};
use sillar_wayland::fake::{Fake, Files, Request};
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

/// Basta para que la ventana tenga teclado y, con el, el foco.
const KEYMAP: &[u8] = b"xkb_keymap {
xkb_keycodes \"k\" { minimum = 8; maximum = 255; <AC01> = 38; };
xkb_types \"t\" { type \"ONE_LEVEL\" { modifiers = none; level_name[Level1] = \"Any\"; }; };
xkb_compatibility \"c\" { };
xkb_symbols \"s\" { key <AC01> { [ a ] }; };
};\0";

/// Lo que el compositor vio en toda la conexion.
#[derive(Debug, Default)]
pub struct Seen {
    /// Lo que el cliente hizo mal segun el protocolo.
    pub violations: Vec<String>,
    /// Fotogramas entregados.
    pub presents: usize,
    pub windows_destroyed: usize,
    /// Lo ultimo que se vio de la primera ventana, `0x00RRGGBB`, y su tamano.
    pub screen: Vec<u32>,
    pub size: (u32, u32),
}

pub struct Compositor {
    path: PathBuf,
    thread: JoinHandle<io::Result<Seen>>,
}

struct Memory;

impl Files for Memory {
    type Fd = OwnedFd;

    fn file(&mut self, bytes: &[u8]) -> OwnedFd {
        // Si falla, el cliente recibe un archivo vacio y la prueba falla por lo que ve.
        let memory = SharedMemory::create(bytes.len()).and_then(|m| m.write(0, bytes).and_then(|()| m.descriptor()));
        memory.unwrap_or_else(|_| File::open("/dev/null").expect("/dev/null").into())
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
        let listener = UnixListener::bind(path)?;
        let thread = std::thread::spawn(move || {
            let (socket, _) = listener.accept()?;
            drop(listener);
            serve(&socket)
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

fn serve(socket: &UnixStream) -> io::Result<Seen> {
    socket.set_nonblocking(true)?;
    let mut fake = Fake::new(Memory);
    let (idle, _keep) = UnixStream::pair()?;
    let mut focused = false;
    loop {
        ipc::wait_stream(socket, false, &idle, &[], None)?;
        let mut buf = [0; 4096];
        let mut fds = Vec::new();
        match ipc::receive_stream(socket, &mut buf, &mut fds) {
            Ok(0) => break,
            Ok(n) => fake.feed(&buf[..n], fds),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            // El cliente se fue con cosas sin leer.
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => break,
            Err(e) => return Err(e),
        }
        if !focused && fake.surfaces.first().is_some_and(|s| s.mapped) {
            focused = true;
            fake.keymap(1, KEYMAP, KEYMAP.len() as u32);
            fake.repeat_info(0, 0);
            fake.key_enter(0);
        }
        for i in 0..fake.surfaces.len() {
            fake.frame(i);
        }
        let (bytes, fds) = fake.take_output();
        if !send_all(socket, &idle, &bytes, &fds)? {
            break;
        }
    }
    let presents = fake.requests.iter().filter(|r| matches!(r, Request::Present { .. })).count();
    let windows_destroyed = fake.requests.iter().filter(|r| matches!(r, Request::DestroyWindow)).count();
    let (screen, size) = fake
        .surfaces
        .first()
        .map_or_else(Default::default, |s| (s.screen.as_chunks::<4>().0.iter().map(|p| u32::from_le_bytes(*p) & 0x00FF_FFFF).collect(), s.size));
    Ok(Seen { violations: std::mem::take(&mut fake.violations), presents, windows_destroyed, screen, size })
}

/// `false` si el cliente ya no esta.
fn send_all(socket: &UnixStream, idle: &UnixStream, mut bytes: &[u8], mut fds: &[OwnedFd]) -> io::Result<bool> {
    while !bytes.is_empty() {
        let count = fds.len().min(ipc::STREAM_SEND);
        match ipc::send_stream(socket, bytes, &fds[..count]) {
            Ok(n) => (bytes, fds) = (&bytes[n..], &fds[count..]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                ipc::wait_stream(socket, true, idle, &[], None)?;
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset) => return Ok(false),
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}
