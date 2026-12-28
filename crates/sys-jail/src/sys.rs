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

/// Lo que hay puesto para la senal `signal`.
pub(crate) fn disposition(signal: u64) -> Result<k::kernel_sigaction, i32> {
    let mut old = k::kernel_sigaction::default();
    // SAFETY: `old` es escribible y del tamano de la del nucleo; sin accion nueva.
    unsafe { raw(k::SYS_RT_SIGACTION, [signal, 0, (&raw mut old) as u64, 8, 0]) }?;
    Ok(old)
}

/// Deja la senal `signal` con `SIG_DFL` o `SIG_IGN`, que no llaman a ningun codigo.
pub(crate) fn set_disposition(signal: u64, ignore: bool) -> Result<(), i32> {
    let new = k::kernel_sigaction { handler: if ignore { k::SIG_IGN } else { k::SIG_DFL }, ..Default::default() };
    // SAFETY: `new` es legible; sin manejador no hacen falta `restorer` ni indicadores.
    unsafe { raw(k::SYS_RT_SIGACTION, [signal, (&raw const new) as u64, 0, 8, 0]) }.map(drop)
}

/// La biblioteca estandar, si al arrancar ve `SIGSEGV` y `SIGBUS` sin tocar, pone su aviso de pila
/// desbordada y da a cada hilo una pila de senales con una pagina de guarda hecha con `mprotect`, que
/// el filtro no deja (quitar la escritura sacaria memoria de la cuenta). Ignoradas, no lo hace; y un
/// fallo de memoria mata igual, porque el nucleo no deja ignorar el propio.
pub(crate) fn no_fault_handlers() -> Result<(), i32> {
    set_disposition(k::SIGSEGV, true)?;
    set_disposition(k::SIGBUS, true)
}

/// Con `SIGCHLD` ignorada (o con `SA_NOCLDWAIT`), heredado de quien arranco el navegador, el nucleo
/// recoge solo a los hijos: no se sabria como acaban y su PID podria ser de otro.
pub(crate) fn keep_dead_children() -> Result<(), i32> {
    let now = disposition(k::SIGCHLD)?;
    if now.handler == k::SIG_IGN || now.flags & k::SA_NOCLDWAIT != 0 {
        set_disposition(k::SIGCHLD, false)?;
    }
    Ok(())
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
