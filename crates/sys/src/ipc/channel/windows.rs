//! El canal en Windows: tuberia con nombre aleatorio, una sola instancia, y E/S overlapped que un
//! evento o un plazo cancelan.

use super::{IpcError, wait_running};
use crate::w32::{self, HANDLE, k32};
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::time::{Duration, Instant};

/// Lo mas que cabe en la cabecera de una trama.
pub(super) const MAX_MESSAGE: usize = u32::MAX as usize;
/// Tamano de los buferes del kernel de la tuberia.
const PIPE_BUFFER: u32 = 64 * 1024;

fn map_io(e: io::Error) -> IpcError {
    match e.raw_os_error() {
        Some(k32::ERROR_BROKEN_PIPE | k32::ERROR_NO_DATA | k32::ERROR_PIPE_NOT_CONNECTED) => IpcError::Disconnected,
        Some(k32::ERROR_OPERATION_ABORTED) => IpcError::Closed,
        _ => IpcError::Io(e),
    }
}

fn new_event() -> io::Result<OwnedHandle> {
    // SAFETY: sin atributos ni nombre; evento de reinicio manual, no senalado.
    w32::owned_or_null(unsafe { k32::CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) })
}

fn timeout_ms(t: Option<Duration>) -> u32 {
    match t {
        None => k32::INFINITE,
        Some(d) => u32::try_from(d.as_millis()).unwrap_or(k32::INFINITE - 1).min(k32::INFINITE - 1),
    }
}

/// Crea los dos extremos conectados de una tuberia duplex anonima de hecho (nombre aleatorio,
/// una sola instancia, sin clientes remotos). Ambos son overlapped y no heredables.
pub(crate) fn pipe_pair() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let name = format!(r"\\.\pipe\sillar-{}-{:016x}{:016x}", k32::GetCurrentProcessId(), w32::random_u64()?, w32::random_u64()?);
    let wname = w32::wide(&name)?;
    // SAFETY: nombre valido terminado en NUL; sin atributos de seguridad (DACL por defecto del
    // token, solo este usuario); FIRST_PIPE_INSTANCE impide que otro proceso lo haya creado antes.
    let server = w32::owned_or_invalid(unsafe {
        k32::CreateNamedPipeW(
            wname.as_ptr(),
            k32::PIPE_ACCESS_DUPLEX | k32::FILE_FLAG_OVERLAPPED | k32::FILE_FLAG_FIRST_PIPE_INSTANCE,
            k32::PIPE_TYPE_BYTE | k32::PIPE_READMODE_BYTE | k32::PIPE_WAIT | k32::PIPE_REJECT_REMOTE_CLIENTS,
            1,
            PIPE_BUFFER,
            PIPE_BUFFER,
            0,
            std::ptr::null(),
        )
    })?;
    // SAFETY: igual que arriba; el cliente solo permite identificacion (no suplantacion).
    let client = w32::owned_or_invalid(unsafe {
        k32::CreateFileW(
            wname.as_ptr(),
            k32::GENERIC_READ | k32::GENERIC_WRITE,
            0,
            std::ptr::null(),
            k32::OPEN_EXISTING,
            k32::FILE_FLAG_OVERLAPPED | k32::SECURITY_SQOS_PRESENT | k32::SECURITY_IDENTIFICATION,
            std::ptr::null_mut(),
        )
    })?;
    // El cliente ya esta conectado: ConnectNamedPipe debe responder ERROR_PIPE_CONNECTED.
    let ev = new_event()?;
    let mut ov = k32::OVERLAPPED { Internal: 0, InternalHigh: 0, Offset: 0, OffsetHigh: 0, hEvent: ev.as_raw_handle() };
    // SAFETY: `server` es valido y `ov` vive hasta que la operacion termina (se espera abajo).
    let ok = unsafe { k32::ConnectNamedPipe(server.as_raw_handle(), &mut ov) };
    if ok == 0 {
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(k32::ERROR_PIPE_CONNECTED) => {}
            Some(k32::ERROR_IO_PENDING) => {
                let mut n = 0;
                // SAFETY: espera a que termine la operacion que usa `ov`.
                w32::check(unsafe { k32::GetOverlappedResult(server.as_raw_handle(), &mut ov, &mut n, 1) })?;
            }
            _ => return Err(e),
        }
    }
    Ok((server, client))
}

/// Con lo que espera un sentido del canal: su evento.
pub(super) struct Waiter(OwnedHandle);

impl Waiter {
    pub(super) fn new() -> io::Result<Waiter> {
        new_event().map(Waiter)
    }
}

/// Un extremo de la tuberia.
pub(super) struct Pipe {
    pipe: OwnedHandle,
    stop: OwnedHandle,
}

pub(super) fn pair() -> io::Result<(Pipe, Pipe)> {
    let (a, b) = pipe_pair()?;
    Ok((Pipe::new(a)?, Pipe::new(b)?))
}

impl Pipe {
    /// El extremo de una tuberia abierta en modo overlapped.
    pub(super) fn new(pipe: OwnedHandle) -> io::Result<Pipe> {
        Ok(Pipe { pipe, stop: new_event()? })
    }

    /// Una operacion overlapped que se puede cancelar con `stop` o por tiempo. Tras un error el
    /// canal queda roto (lo anota quien llama).
    fn transfer(&self, ev: HANDLE, write: bool, ptr: *mut u8, len: u32, timeout: Option<Duration>) -> Result<usize, IpcError> {
        let h = self.pipe.as_raw_handle();
        let mut ov = k32::OVERLAPPED { Internal: 0, InternalHigh: 0, Offset: 0, OffsetHigh: 0, hEvent: ev };
        // SAFETY: `ptr` apunta a `len` bytes validos que el llamante mantiene vivos; `ov` vive en
        // esta pila y no se sale de la funcion hasta que el kernel termina con ambos.
        let ok = unsafe {
            if write { k32::WriteFile(h, ptr, len, std::ptr::null_mut(), &mut ov) } else { k32::ReadFile(h, ptr, len, std::ptr::null_mut(), &mut ov) }
        };
        if ok == 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(k32::ERROR_IO_PENDING) {
                return Err(map_io(e));
            }
        }
        let handles = [ev, self.stop.as_raw_handle()];
        // SAFETY: dos handles de evento validos.
        let wait = |t: Option<Duration>| unsafe { k32::WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout_ms(t)) };
        let w = match timeout {
            None => wait(None),
            Some(limit) => wait_running(limit, Instant::now, |slice| Some(wait(Some(slice))).filter(|&w| w != k32::WAIT_TIMEOUT)).unwrap_or(k32::WAIT_TIMEOUT),
        };
        let mut n = 0u32;
        if w != k32::WAIT_OBJECT_0 {
            let err = match w {
                k32::WAIT_TIMEOUT => IpcError::TimedOut,
                1 => IpcError::Closed,
                _ => IpcError::Io(io::Error::last_os_error()),
            };
            // SAFETY: cancela la operacion de `ov` y espera a que el kernel deje de usar `ov` y
            // el bufer antes de devolver.
            unsafe {
                k32::CancelIoEx(h, &mut ov);
                k32::GetOverlappedResult(h, &mut ov, &mut n, 1);
            }
            return Err(err);
        }
        // SAFETY: la operacion termino (evento senalado); solo se recoge el resultado.
        if unsafe { k32::GetOverlappedResult(h, &mut ov, &mut n, 0) } == 0 {
            return Err(map_io(io::Error::last_os_error()));
        }
        Ok(n as usize)
    }

    /// Lee lo que haya, hasta `buf.len()` bytes (menos de 4 GiB).
    pub(super) fn read(&self, w: &mut Waiter, buf: &mut [u8], timeout: Option<Duration>) -> Result<usize, IpcError> {
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        self.transfer(w.0.as_raw_handle(), false, buf.as_mut_ptr(), len, timeout)
    }

    pub(super) fn write(&self, w: &mut Waiter, buf: &[u8], timeout: Option<Duration>) -> Result<usize, IpcError> {
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        // WriteFile no escribe en el bufer: el puntero mutable solo satisface la firma comun.
        self.transfer(w.0.as_raw_handle(), true, buf.as_ptr().cast_mut(), len, timeout)
    }

    /// En Windows un handle se duplica directamente en el otro proceso: nada viaja por delante.
    pub(super) fn flush(&self, _: &mut Waiter, _: Option<Duration>) -> Result<(), IpcError> {
        Ok(())
    }

    /// No hay tramas propias: toda cabecera es la de un mensaje.
    pub(super) fn own_frame(&self, _: &mut Waiter, _header: u32, _: Option<Duration>) -> Result<bool, IpcError> {
        Ok(false)
    }

    /// Cancela las operaciones en curso y las que vengan.
    pub(super) fn stop(&self) {
        // SAFETY: `stop` es un evento valido propiedad de `self`.
        unsafe { k32::SetEvent(self.stop.as_raw_handle()) };
    }
}

impl super::Channel {
    /// Envuelve el extremo de una tuberia abierta en modo overlapped.
    pub(crate) fn from_pipe(pipe: OwnedHandle, limits: super::Limits) -> io::Result<super::Channel> {
        super::Channel::new(Pipe::new(pipe)?, limits)
    }
}
