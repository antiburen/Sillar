//! `getpass` de la libc: lee de la terminal de control sin eco.

use std::ffi::{CStr, c_char};
use std::io::{self, IsTerminal};
use std::sync::Mutex;

use super::{MAX_SECRET, Secret};

unsafe extern "C" {
    fn getpass(prompt: *const c_char) -> *mut c_char;
}

/// `getpass` devuelve siempre el mismo bufer: de uno en uno.
static ONE: Mutex<()> = Mutex::new(());

pub(super) fn read_secret() -> io::Result<Secret> {
    if !std::io::stdin().is_terminal() {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "the input is not a terminal"));
    }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: el texto es una cadena de C; lo que devuelve es nulo o una cadena suya, valida hasta
    // la siguiente llamada, y `ONE` impide que la haya.
    let line = unsafe { getpass(c"".as_ptr()) };
    if line.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: no es nulo y acaba en cero (lo de arriba).
    let len = unsafe { CStr::from_ptr(line) }.count_bytes();
    // SAFETY: esos `len` bytes son del bufer de `getpass`, escribibles y sin mas referencias.
    let bytes = unsafe { std::slice::from_raw_parts_mut(line.cast::<u8>(), len) };
    let out = (len <= MAX_SECRET).then(|| Secret(bytes.to_vec()));
    crate::memory::wipe(bytes);
    out.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "the line is too long"))
}
