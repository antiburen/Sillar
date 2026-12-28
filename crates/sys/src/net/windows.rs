//! Sockets en Windows: Winsock.

use crate::w32::k32::CancelIoEx;
use sillar_sys_ffi::com::{self, ComPtr};
use sillar_sys_ffi::com_call;
use std::ffi::c_void;
use std::io;
use std::net::TcpStream;
use std::os::windows::io::AsRawSocket;

pub(super) const SOL_SOCKET: i32 = 0xffff;
pub(super) const SO_KEEPALIVE: i32 = 0x0008;
pub(super) const IPPROTO_TCP: i32 = 6;
/// Segundos sin recibir nada antes del primer sondeo (Windows 10 1709).
pub(super) const TCP_KEEPIDLE: i32 = 3;
/// Segundos entre sondeos sin respuesta (Windows 10 1709).
pub(super) const TCP_KEEPINTVL: i32 = 17;
pub(super) const MAX_SECONDS: u32 = u32::MAX;
/// `WSAENETRESET`: el keepalive dio la conexion por muerta; lo reciben las llamadas en curso.
pub(super) const KEEPALIVE_FAILED: i32 = 10052;
/// `WSAENOTCONN`, en las llamadas siguientes.
pub(super) const AFTER_KEEPALIVE: i32 = 10057;

#[link(name = "ws2_32")]
unsafe extern "system" {
    fn setsockopt(socket: usize, level: i32, name: i32, value: *const u8, len: i32) -> i32;
    fn getsockopt(socket: usize, level: i32, name: i32, value: *mut u8, len: *mut i32) -> i32;
    fn WSAGetLastError() -> i32;
}

/// Windows sondea 10 veces sin decirle nada.
pub(super) fn set_probes(_stream: &TcpStream) -> io::Result<()> {
    Ok(())
}

/// `shutdown` no saca de una escritura que aguarda sitio porque el otro extremo no lee.
pub(super) fn abort(stream: &TcpStream) {
    let _ = stream.shutdown(std::net::Shutdown::Both);
    // SAFETY: el socket sigue abierto mientras dura el prestamo de `stream`; sin estructura, se
    // cancelan todas sus operaciones pendientes en este proceso, que acaban con error.
    unsafe { CancelIoEx(stream.as_raw_socket() as _, std::ptr::null_mut()) };
}

pub(super) fn set(stream: &TcpStream, level: i32, name: i32, value: u32) -> io::Result<()> {
    let socket = stream.as_raw_socket() as usize;
    // SAFETY: el socket sigue abierto mientras dura el prestamo de `stream`; `value` es un `u32`
    // vivo y la longitud que se da es la suya.
    let r = unsafe { setsockopt(socket, level, name, (&raw const value).cast(), size_of::<u32>() as i32) };
    result(r)
}

pub(super) fn get(stream: &TcpStream, level: i32, name: i32) -> io::Result<u32> {
    let socket = stream.as_raw_socket() as usize;
    let mut value = 0u32;
    let mut len = size_of::<u32>() as i32;
    // SAFETY: el socket sigue abierto mientras dura el prestamo de `stream`; `value` y `len` son
    // locales vivas y `len` dice el tamano de `value`, que no se sobrepasa.
    let r = unsafe { getsockopt(socket, level, name, (&raw mut value).cast(), &raw mut len) };
    result(r).map(|()| value)
}

fn result(r: i32) -> io::Result<()> {
    if r == 0 {
        return Ok(());
    }
    // SAFETY: no recibe nada; lee el ultimo error de Winsock de este hilo.
    Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }))
}

/// `NetworkListManager` e `INetworkCostManager`.
const CLSID_NETWORK_LIST_MANAGER: com::GUID = nlm(0xDCB0_0C01);
const IID_NETWORK_COST_MANAGER: com::GUID = nlm(0xDCB0_0008);

const fn nlm(data1: u32) -> com::GUID {
    com::guid(data1, 0x570F, 0x4A9B, [0x8D, 0x69, 0x19, 0x9F, 0xDB, 0xA5, 0x72, 0x3B])
}

/// Las marcas de coste de la conexion a Internet.
pub(super) fn connection_cost() -> Option<u32> {
    com::init_thread().ok()?;
    let api = com::Combase::get().ok()?;
    let mut out = std::ptr::null_mut();
    // SAFETY: GUID constantes; `out` recibe una referencia. 23 = CLSCTX_ALL (lo lleva un servicio).
    let manager = unsafe {
        let hr = (api.CoCreateInstance)(&CLSID_NETWORK_LIST_MANAGER, std::ptr::null_mut(), 23, &IID_NETWORK_COST_MANAGER, &mut out);
        ComPtr::from_out(hr, out).ok()?
    };
    let mut cost = 0u32;
    // SAFETY: `GetCost` es la posicion 3 de `INetworkCostManager`; la salida es escribible y sin
    // destino (nulo) da el coste de la conexion en general.
    let hr = unsafe { com_call!(manager.as_ptr(), 3, fn(*mut u32, *const c_void) -> i32, &mut cost, std::ptr::null()) };
    com::hr_check(hr).ok().map(|()| cost)
}

#[cfg(test)]
pub(super) mod tests {
    /// `WSAECONNRESET`.
    pub(in super::super) const RESET: i32 = 10054;
}
