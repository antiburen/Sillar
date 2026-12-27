//! La unica puerta al nucleo: `syscall` y el error que deja. Nada de aqui reserva memoria.

use sillar_sys_ffi::{linux, linux_jail as k};
use std::ffi::{CStr, c_long};

/// El valor que devuelve la llamada, o el numero de error.
///
/// # Safety
/// Los argumentos que la llamada `number` tome como punteros han de ser validos para lo que haga con
/// ellos durante la llamada.
pub(crate) unsafe fn raw(number: c_long, args: [u64; 5]) -> Result<i64, i32> {
    let [a, b, c, d, e] = args;
    // SAFETY: lo garantiza quien llama.
    let r = unsafe { linux::syscall(number, a, b, c, d, e) };
    // Leer `errno` no reserva memoria.
    if r == -1 { Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0)) } else { Ok(r) }
}

/// `prctl` con una opcion cuyos argumentos son numeros (todas las de este crate).
pub(crate) fn prctl(option: u64, a: u64, b: u64) -> Result<i64, i32> {
    // SAFETY: las opciones que se pasan aqui no toman punteros; el nucleo no toca memoria.
    unsafe { raw(k::SYS_PRCTL, [option, a, b, 0, 0]) }
}

pub(crate) fn open(path: &CStr, flags: u64) -> Result<u64, i32> {
    // SAFETY: ruta acabada en cero.
    unsafe { raw(k::SYS_OPENAT, [k::AT_FDCWD, path.as_ptr() as u64, flags | k::O_CLOEXEC, 0, 0]) }.map(|fd| fd as u64)
}

pub(crate) fn write(fd: u64, data: &[u8]) -> Result<usize, i32> {
    // SAFETY: `data` es legible durante su longitud.
    unsafe { raw(k::SYS_WRITE, [fd, data.as_ptr() as u64, data.len() as u64, 0, 0]) }.map(|n| n as usize)
}

pub(crate) fn read(fd: u64, buf: &mut [u8]) -> Result<usize, i32> {
    // SAFETY: `buf` es escribible durante su longitud.
    unsafe { raw(k::SYS_READ, [fd, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0]) }.map(|n| n as usize)
}

/// Escribe `data` de una vez en `path`, que ya existe (los de `/proc` no admiten a trozos).
pub(crate) fn write_file(path: &CStr, data: &[u8]) -> Result<(), i32> {
    let fd = open(path, k::O_WRONLY)?;
    let written = write(fd, data);
    // SAFETY: descriptor recien abierto y sin otro dueno.
    let closed = unsafe { raw(k::SYS_CLOSE, [fd, 0, 0, 0, 0]) };
    let written = written?;
    closed?;
    if written == data.len() { Ok(()) } else { Err(0) }
}

pub(crate) fn exit(code: u64) -> ! {
    // SAFETY: solo un numero.
    let _ = unsafe { raw(k::SYS_EXIT_GROUP, [code, 0, 0, 0, 0]) };
    // `exit_group` no vuelve.
    k::_exit(code as i32)
}

/// Delante del texto de un fallo por no poder usar espacios de usuario.
pub(crate) const USERNS: &str = "userns:";

/// Un paso del hijo que no ha salido: que era y el error. Se cuenta por el aviso.
#[derive(Debug)]
pub(crate) struct Failure {
    prefix: &'static str,
    layer: &'static str,
    what: &'static str,
    errno: i32,
}

impl Failure {
    pub(crate) fn new(what: &'static str, errno: i32) -> Failure {
        Failure { prefix: "", layer: "", what, errno }
    }

    pub(crate) fn at(what: &'static str) -> impl Fn(i32) -> Failure {
        move |errno| Failure::new(what, errno)
    }

    pub(crate) fn userns(what: &'static str) -> impl Fn(i32) -> Failure {
        move |errno| Failure { prefix: USERNS, layer: "", what, errno }
    }

    /// El texto, para las pruebas.
    #[cfg(test)]
    pub(crate) fn text(&self) -> String {
        let colon = if self.layer.is_empty() { "" } else { ": " };
        format!("{}{}{colon}{} ({})", self.prefix, self.layer, self.what, self.errno)
    }

    /// `F`, el error y el texto en `fd`. Si no se puede, quien lee vera el proceso acabar.
    pub(crate) fn report(&self, fd: u64) {
        let mut out = [0u8; 256];
        out[0] = b'F';
        out[1..5].copy_from_slice(&self.errno.to_le_bytes());
        let mut len = 5;
        let colon = if self.layer.is_empty() { "" } else { ": " };
        for part in [self.prefix, self.layer, colon, self.what] {
            let n = part.len().min(out.len() - len);
            out[len..len + n].copy_from_slice(&part.as_bytes()[..n]);
            len += n;
        }
        let _ = write(fd, &out[..len]);
    }
}

impl From<crate::seal::Error> for Failure {
    fn from(e: crate::seal::Error) -> Failure {
        Failure { prefix: "", layer: crate::launch::step_name(e.step), what: e.what, errno: e.errno }
    }
}
