//! Comunicacion entre procesos: canal duplex enmarcado (en Windows, una tuberia con nombre; en
//! Linux, un par de sockets) y memoria compartida (secciones; en Linux, `memfd` sellados cuyos
//! descriptores viajan por el canal, solo del navegador a sus hijos).
//!
//! Formato de trama: longitud `u32` little-endian seguida de los bytes del mensaje. El
//! receptor nunca reserva memoria segun la longitud declarada: crece por bloques a medida
//! que llegan los datos y corta en [`Limits::max_message`]. En Linux, el bit alto de la longitud
//! marca una trama de descriptores, que va delante del mensaje que los cita.

mod channel;
#[cfg(target_os = "linux")]
mod handoff;
#[cfg(target_os = "linux")]
pub(crate) mod loops;
mod shm;

pub use channel::{AsyncChannel, Channel, IpcError, Limits, Patience};
pub use shm::{FrozenMemory, Peer, SharedAccess, SharedHandle, SharedMemory};

#[cfg(target_os = "linux")]
pub(crate) use channel::ChildPeer;
#[cfg(windows)]
pub(crate) use channel::pipe_pair;
#[cfg(target_os = "linux")]
pub(crate) use channel::{STREAM_SEND, receive_stream, send_stream, set_nonblocking, wait_stream};
#[cfg(target_os = "linux")]
pub(crate) use shm::{frozen_copy, reopen};

/// Solo para pruebas: lo que necesita el otro extremo del cable de Wayland (`sillar-compositor`).
#[cfg(all(target_os = "linux", feature = "pruebas"))]
pub mod stream {
    pub use super::channel::{STREAM_SEND, receive_stream, send_stream, wait_stream};

    /// Un archivo en memoria con `bytes`, para pasar su descriptor.
    pub fn file(bytes: &[u8]) -> std::io::Result<std::os::fd::OwnedFd> {
        let memory = super::SharedMemory::create(bytes.len())?;
        memory.write(0, bytes)?;
        memory.descriptor()
    }
}
