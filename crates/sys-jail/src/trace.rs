//! Solo con `pruebas`: en vez de matar sin decir nada, el filtro manda `SIGSYS` y el manejador
//! escribe el numero de la llamada en la salida de errores antes de salir. Se pide con la variable
//! [`VARIABLE`] en quien lanza, y solo si su salida de errores es una tuberia o un socket (un
//! archivo mataria al hijo al escribir, por su `RLIMIT_FSIZE`, y un terminal no se hereda).

use sillar_sys_ffi::linux_jail as k;
use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) const VARIABLE: &str = "SILLAR_SANDBOX_TRACE";
const VARIABLE_C: &CStr = c"SILLAR_SANDBOX_TRACE";
static ON: AtomicBool = AtomicBool::new(false);

/// En el navegador: si hay que dejar al hijo la salida de errores.
pub(crate) fn wanted() -> bool {
    use std::os::unix::fs::FileTypeExt;
    std::env::var_os(VARIABLE).is_some() && std::fs::metadata("/proc/self/fd/2").is_ok_and(|m| m.file_type().is_fifo() || m.file_type().is_socket())
}

pub(crate) fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// En el hijo, antes del filtro.
pub(crate) fn prepare() -> Result<(), i32> {
    // SAFETY: cadena estatica; antes de `main` nadie cambia el entorno.
    if unsafe { k::getenv(VARIABLE_C.as_ptr()) }.is_null() {
        return Ok(());
    }
    k::report_trapped_calls()?;
    ON.store(true, Ordering::Relaxed);
    Ok(())
}
