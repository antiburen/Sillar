//! Las ventanas de Linux estan en `sillar_desktop::window`, en Rust seguro. Aqui, lo que piden al nucleo
//! (memoria compartida, el socket del compositor y el de otros arranques) y lo de `window` que necesita piezas
//! de este crate (el proceso, el usuario, el dialogo de identidad).

use crate::ipc::{self, SharedMemory, loops};
use crate::process::{Process, ProcessAccess};
use sillar_desktop::window::{self as desktop, Kernel, Memory, Received, missing};
pub use sillar_desktop::window::{
    EventLoopProxy, MAX_LOOP_MESSAGE, Window, clipboard, headless, prefers_reduced_motion, set_headless, silent_browser_running, visible_window_titles,
    wait_for_vblank,
};
use sillar_sys_ffi::linux as libc;
use std::any::Any;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

struct Linux;

impl Kernel for Linux {
    fn euid(&self) -> u32 {
        libc::geteuid()
    }

    fn stream_fds(&self) -> usize {
        ipc::STREAM_SEND
    }

    fn set_nonblocking(&self, fd: &OwnedFd) -> io::Result<()> {
        ipc::set_nonblocking(fd)
    }

    fn send_stream(&self, socket: &UnixStream, data: &[u8], fds: &[OwnedFd]) -> io::Result<usize> {
        ipc::send_stream(socket, data, fds)
    }

    fn receive_stream(&self, socket: &UnixStream, buf: &mut [u8], arrived: &mut Vec<OwnedFd>) -> io::Result<usize> {
        ipc::receive_stream(socket, buf, arrived)
    }

    fn wait_stream(
        &self,
        socket: &UnixStream,
        write: bool,
        wake: &UnixStream,
        others: &[(i32, bool)],
        timeout: Option<Duration>,
    ) -> io::Result<(bool, bool, bool)> {
        ipc::wait_stream(socket, write, wake, others, timeout)
    }

    fn create_memory(&self, len: usize) -> io::Result<(Box<dyn Memory>, OwnedFd)> {
        let memory = SharedMemory::create(len)?;
        let fd = memory.descriptor()?;
        Ok((Box::new(memory), fd))
    }

    fn listen(&self, name: &str, max: usize, mut deliver: Box<dyn FnMut(Box<dyn Received>) -> bool + Send>) -> io::Result<Box<dyn Any>> {
        let listener = loops::listen(name, max, move |m| deliver(Box::new(m)))?;
        Ok(Box::new(listener))
    }
}

impl Memory for SharedMemory {
    fn write(&self, offset: usize, data: &[u8]) -> io::Result<()> {
        SharedMemory::write(self, offset, data)
    }
}

impl Received for loops::Incoming {
    fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    fn take(self: Box<Self>) -> Vec<u8> {
        self.taken();
        self.data
    }
}

/// Bucle de eventos del hilo actual (uno por hilo). Sus metodos son los de `sillar_desktop::window::EventLoop`.
pub struct EventLoop(desktop::EventLoop);

impl std::ops::Deref for EventLoop {
    type Target = desktop::EventLoop;

    fn deref(&self) -> &desktop::EventLoop {
        &self.0
    }
}

impl EventLoop {
    pub fn new() -> io::Result<EventLoop> {
        // Solo en la compilacion de pruebas: el programa entero sin escritorio, sin que el haga nada.
        #[cfg(feature = "pruebas")]
        if std::env::var_os("SILLAR_SIN_PANTALLA").is_some() {
            desktop::set_headless(true);
        }
        desktop::EventLoop::start(&Linux).map(EventLoop)
    }
}

/// Envia `data` al bucle que escucha con `name` en otro proceso del usuario, con el testigo de activacion
/// (`XDG_ACTIVATION_TOKEN`) con el que arranco este, y espera como mucho `wait` a que lo recoja.
pub fn send_to_loop(name: &str, data: &[u8], wait: Duration) -> io::Result<()> {
    if data.len() > MAX_LOOP_MESSAGE {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "mensaje demasiado grande"));
    }
    loops::send(name, data, wait)
}

/// Termina el proceso dueno del bucle que escucha con ese `name`, solo si ejecuta `exe`, y espera a que
/// acabe. Para un navegador colgado.
pub fn end_loop_owner(name: &str, exe: &Path) -> io::Result<()> {
    let pid = loops::owner(name)?;
    let process = Process::open(pid, ProcessAccess::Manage)?;
    if pid == crate::process::current_pid() || std::fs::canonicalize(process.image_path()?)? != std::fs::canonicalize(exe)? {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "no es este programa"));
    }
    process.terminate(Duration::from_secs(20))
}

/// Dialogo de comprobacion de identidad.
pub mod auth {
    use super::{Window, missing};
    pub use crate::window::data::{Reauth, ReauthPrompt};
    use std::io;

    /// El sistema no ofrece el dialogo.
    pub fn available() -> bool {
        false
    }

    impl ReauthPrompt {
        pub fn show(&self, _owner: Option<&Window>) -> io::Result<Reauth> {
            Err(missing())
        }
    }
}

/// Dialogos del sistema (`sillar_desktop::window::dialog`), con el usuario del proceso.
pub mod dialog {
    pub use sillar_desktop::window::dialog::{Buttons, DialogOwner, FileFilter, message, open_files, pick_folder, save_file, save_file_in};
    use sillar_sys_ffi::linux as libc;
    use std::io;
    use std::path::PathBuf;

    /// El portal no deja pedir que lo elegido no quede en los recientes: `remember` no cambia nada.
    pub fn choose(owner: DialogOwner, title: &str, filters: &[FileFilter], multiple: bool, folder: bool, remember: bool) -> io::Result<Vec<PathBuf>> {
        sillar_desktop::window::dialog::choose(libc::geteuid(), owner, title, filters, multiple, folder, remember)
    }

    pub fn choose_save(owner: DialogOwner, title: &str, filters: &[FileFilter], suggested_name: &str, remember: bool) -> io::Result<Vec<PathBuf>> {
        sillar_desktop::window::dialog::choose_save(libc::geteuid(), owner, title, filters, suggested_name, remember)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn there_is_no_identity_dialog() {
        assert!(!super::auth::available());
    }
}
