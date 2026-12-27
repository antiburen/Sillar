//! Sockets en Linux: las mismas opciones con otros numeros.

use sillar_sys_ffi::linux as libc;
use std::io;
use std::net::TcpStream;
use std::os::fd::AsRawFd;

pub(super) use libc::{IPPROTO_TCP, SO_KEEPALIVE, SOL_SOCKET, TCP_KEEPIDLE, TCP_KEEPINTVL};

/// El nucleo no admite mas (`MAX_TCP_KEEPIDLE` y `MAX_TCP_KEEPINTVL`).
pub(super) const MAX_SECONDS: u32 = 32767;
/// `ETIMEDOUT`: el otro extremo no contesto a los sondeos (o a lo que se le reenviaba). Un plazo
/// de lectura o escritura vencido es otro error.
pub(super) const KEEPALIVE_FAILED: i32 = libc::ETIMEDOUT;
/// `EPIPE`: lo que dan las escrituras siguientes (las lecturas, el final).
pub(super) const AFTER_KEEPALIVE: i32 = 32;

/// Los sondeos sin respuesta que dan la conexion por muerta: los de Windows.
const PROBES: u32 = 10;

pub(super) fn set_probes(stream: &TcpStream) -> io::Result<()> {
    set(stream, IPPROTO_TCP, libc::TCP_KEEPCNT, PROBES)
}

/// `shutdown` saca de las lecturas y de las escrituras que esperan.
pub(super) fn abort(stream: &TcpStream) {
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

pub(super) fn set(stream: &TcpStream, level: i32, name: i32, value: u32) -> io::Result<()> {
    let len = size_of::<u32>() as u32;
    // SAFETY: el socket sigue abierto mientras dura el prestamo de `stream`; `value` es un `u32`
    // vivo y la longitud que se da es la suya.
    libc::check(unsafe { libc::setsockopt(stream.as_raw_fd(), level, name, (&raw const value).cast(), len) }).map(drop)
}

pub(super) fn get(stream: &TcpStream, level: i32, name: i32) -> io::Result<u32> {
    let mut value = 0u32;
    let mut len = size_of::<u32>() as u32;
    // SAFETY: el socket sigue abierto mientras dura el prestamo de `stream`; `value` y `len` son
    // locales vivas y `len` dice el tamano de `value`, que no se sobrepasa.
    libc::check(unsafe { libc::getsockopt(stream.as_raw_fd(), level, name, (&raw mut value).cast(), &raw mut len) })?;
    Ok(value)
}

#[cfg(test)]
pub(super) mod tests {
    /// `ECONNRESET`.
    pub(in super::super) const RESET: i32 = 104;
}
