//! La unica puerta al nucleo: `syscall` y el error que deja.

use sillar_sys_ffi::{linux, linux_jail as k};
use std::ffi::c_long;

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
