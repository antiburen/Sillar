//! Peticion de energia de Windows: mientras viva, la pantalla no se apaga o el equipo no se suspende por inactividad, sin cambiar ajustes
//! (`powercfg /requests` la ensena). Si el proceso muere, se suelta. No es `SetThreadExecutionState`, que depende del hilo que la pidio.

use crate::w32::{self, HANDLE};
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    Display = 0,
    System = 1,
}

/// `REASON_CONTEXT` con una sola frase; `rest` es el hueco de la otra forma de la union.
#[repr(C)]
struct Reason {
    version: u32,
    flags: u32,
    text: *const u16,
    rest: [usize; 2],
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn PowerCreateRequest(context: *const Reason) -> HANDLE;
    fn PowerSetRequest(request: HANDLE, kind: i32) -> i32;
    fn PowerClearRequest(request: HANDLE, kind: i32) -> i32;
}

#[derive(Debug)]
pub struct PowerRequest {
    handle: OwnedHandle,
    keep: Keep,
}

impl PowerRequest {
    pub fn new(keep: Keep, reason: &str) -> io::Result<PowerRequest> {
        let text = w32::wide(reason)?;
        // Version 0 y `POWER_REQUEST_CONTEXT_SIMPLE_STRING`.
        let context = Reason { version: 0, flags: 1, text: text.as_ptr(), rest: [0; 2] };
        // SAFETY: la estructura y su frase viven durante la llamada, que las copia.
        let raw = unsafe { PowerCreateRequest(&context) };
        if raw as isize == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: manija nueva y sin otro dueno.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw.cast()) };
        // SAFETY: manija viva.
        if unsafe { PowerSetRequest(handle.as_raw_handle().cast(), keep as i32) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(PowerRequest { handle, keep })
    }
}

impl Drop for PowerRequest {
    fn drop(&mut self) {
        // SAFETY: manija viva; se cierra despues.
        unsafe { PowerClearRequest(self.handle.as_raw_handle().cast(), self.keep as i32) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_takes_and_drops_a_request() {
        super::PowerRequest::new(super::Keep::System, "sillar-sys: prueba").unwrap();
    }
}
