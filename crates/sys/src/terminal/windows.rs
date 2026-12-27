//! La consola de Windows sin `ENABLE_ECHO_INPUT` mientras se lee.

use std::io;

use sillar_sys_ffi::k32;
use sillar_sys_ffi::w32::HANDLE;

use super::{MAX_SECRET, Secret};

pub(super) fn read_secret() -> io::Result<Secret> {
    read_from(k32::GetStdHandle(k32::STD_INPUT_HANDLE))
}

/// Devuelve a la consola el modo que tenia, se salga por donde se salga.
struct Restore(HANDLE, u32);

impl Drop for Restore {
    fn drop(&mut self) {
        // SAFETY: el handle es el que acepto `GetConsoleMode`; un modo que ya tuvo.
        unsafe { k32::SetConsoleMode(self.0, self.1) };
    }
}

fn read_from(input: HANDLE) -> io::Result<Secret> {
    let mut mode = 0;
    // SAFETY: `mode` es escribible; un handle que no sea de consola solo hace que falle.
    if unsafe { k32::GetConsoleMode(input, &mut mode) } == 0 {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "the input is not a console"));
    }
    let quiet = (mode & !k32::ENABLE_ECHO_INPUT) | k32::ENABLE_LINE_INPUT | k32::ENABLE_PROCESSED_INPUT;
    // SAFETY: el mismo handle de consola.
    if unsafe { k32::SetConsoleMode(input, quiet) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _restore = Restore(input, mode);
    // Tamano fijo: un vector que creciera dejaria copias sin borrar.
    let mut wide = [0u16; MAX_SECRET];
    let mut len = 0;
    let done = loop {
        let free = &mut wide[len..];
        if free.is_empty() {
            break Err(io::Error::new(io::ErrorKind::InvalidData, "the line is too long"));
        }
        let mut read = 0;
        // SAFETY: `free` es escribible en `free.len()` unidades, que caben en 32 bits, y `read` tambien.
        let ok = unsafe { k32::ReadConsoleW(input, free.as_mut_ptr(), free.len() as u32, &mut read, std::ptr::null()) };
        if ok == 0 {
            break Err(io::Error::last_os_error());
        }
        if read == 0 {
            break Err(io::Error::new(io::ErrorKind::Interrupted, "reading was cancelled"));
        }
        let start = len;
        len += (read as usize).min(free.len());
        if let Some(end) = wide[start..len].iter().position(|&c| c == u16::from(b'\r') || c == u16::from(b'\n')) {
            break Ok(start + end);
        }
    };
    let out = done.and_then(|end| utf8(&wide[..end]));
    crate::memory::wipe_words(&mut wide);
    out
}

/// UTF-16 a UTF-8 en un vector que no crece.
fn utf8(wide: &[u16]) -> io::Result<Secret> {
    // Cada unidad da como mucho tres bytes.
    let mut out = Secret(Vec::with_capacity(wide.len() * 3));
    for c in char::decode_utf16(wide.iter().copied()) {
        let c = c.map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "the line is not valid UTF-16"))?;
        out.0.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::AsRawHandle;

    /// Con un archivo o una tuberia por entrada no se lee nada.
    #[test]
    fn sin_consola_no_se_lee() {
        let file = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
        let e = read_from(file.as_raw_handle().cast()).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    fn lo_tecleado_pasa_a_utf8() {
        let wide: Vec<u16> = "contrase\u{f1}a \u{20ac} \u{1f511}".encode_utf16().collect();
        assert_eq!(utf8(&wide).unwrap().as_bytes(), "contrase\u{f1}a \u{20ac} \u{1f511}".as_bytes());
        assert!(utf8(&[0xd800]).is_err());
    }
}
