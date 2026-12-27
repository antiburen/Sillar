//! Comunicacion entre procesos: canal duplex enmarcado (en Windows, una tuberia con nombre; en
//! Linux, un par de sockets) y memoria compartida (por ahora, solo en Windows).
//!
//! Formato de trama: longitud `u32` little-endian seguida de los bytes del mensaje. El
//! receptor nunca reserva memoria segun la longitud declarada: crece por bloques a medida
//! que llegan los datos y corta en [`Limits::max_message`].

mod channel;
#[cfg(windows)]
mod shm;

pub use channel::{AsyncChannel, Channel, IpcError, Limits, Patience};
#[cfg(windows)]
pub use shm::{FrozenMemory, SharedAccess, SharedHandle, SharedMemory};

#[cfg(windows)]
pub(crate) use channel::pipe_pair;
