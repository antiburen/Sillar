//! Lo que las ventanas de Linux piden al nucleo y no se puede hacer sin `unsafe`: lo pone quien las usa.

use std::any::Any;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::time::Duration;

/// Memoria compartida con el compositor.
pub trait Memory {
    fn write(&self, offset: usize, data: &[u8]) -> io::Result<()>;
}

/// Lo que ha enviado otro proceso del usuario.
pub trait Received: Send {
    /// El testigo de activacion con el que llego, si traia.
    fn token(&self) -> Option<&str>;
    /// Dice a quien lo envio que se ha recogido y da los datos.
    fn take(self: Box<Self>) -> Vec<u8>;
}

pub trait Kernel {
    /// El usuario del proceso, para el bus de sesion.
    fn euid(&self) -> u32;
    /// Cuantos descriptores caben en un envio de [`Self::send_stream`].
    fn stream_fds(&self) -> usize;
    fn set_nonblocking(&self, fd: &OwnedFd) -> io::Result<()>;
    /// Escribe sin esperar; los descriptores van con el primer byte.
    fn send_stream(&self, socket: &UnixStream, data: &[u8], fds: &[OwnedFd]) -> io::Result<usize>;
    fn receive_stream(&self, socket: &UnixStream, buf: &mut [u8], arrived: &mut Vec<OwnedFd>) -> io::Result<usize>;
    /// Espera a `socket` (tambien a poder escribir, con `write`), a `wake` o a `others`; dice si se puede
    /// leer, escribir y si han despertado.
    fn wait_stream(
        &self,
        socket: &UnixStream,
        write: bool,
        wake: &UnixStream,
        others: &[(i32, bool)],
        timeout: Option<Duration>,
    ) -> io::Result<(bool, bool, bool)>;
    /// `len` bytes a cero y un descriptor de ellos para el compositor.
    fn create_memory(&self, len: usize) -> io::Result<(Box<dyn Memory>, OwnedFd)>;
    /// Escucha con `name` a otros procesos del usuario y da cada mensaje, de `max` bytes como mucho, a
    /// `deliver` en otro hilo. Deja de escuchar al soltar lo que devuelve.
    fn listen(&self, name: &str, max: usize, deliver: Box<dyn FnMut(Box<dyn Received>) -> bool + Send>) -> io::Result<Box<dyn Any>>;
}

/// El socket en escucha y por donde su hilo entrega lo que llega. Se suelta antes el socket.
pub(crate) type Inbox = (Box<dyn Any>, std::sync::mpsc::Receiver<Box<dyn Received>>);
