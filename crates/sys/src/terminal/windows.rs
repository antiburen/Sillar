//! La consola de Windows sin `ENABLE_ECHO_INPUT` mientras se lee.

use std::io;
use std::sync::{Mutex, PoisonError};

use sillar_sys_ffi::k32;
use sillar_sys_ffi::w32::{BOOL, HANDLE};

use super::{MAX_SECRET, Secret};

/// De una lectura en una: lo que hay que devolver a la consola es de una sola.
static ONE: Mutex<()> = Mutex::new(());

/// La consola silenciada ahora y el modo que tenia.
static QUIET: Mutex<Option<(usize, u32)>> = Mutex::new(None);

/// Ctrl+C, Ctrl+Pausa o cerrar la ventana acaban el proceso sin soltar [`Restore`]: el modo se
/// devuelve aqui, y despues actua el manejador de siempre.
unsafe extern "system" fn on_ctrl(_event: u32) -> BOOL {
    if let Some((input, mode)) = *QUIET.lock().unwrap_or_else(PoisonError::into_inner) {
        // SAFETY: el handle de consola que se silencio y un modo que ya tuvo.
        unsafe { k32::SetConsoleMode(input as HANDLE, mode) };
    }
    0
}

pub(super) fn read_secret() -> io::Result<Secret> {
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    read_from(k32::GetStdHandle(k32::STD_INPUT_HANDLE))
}

/// Devuelve a la consola el modo que tenia, se salga por donde se salga.
struct Restore(HANDLE, u32);

impl Restore {
    /// Antes de tocar el modo: que no haya un instante sin quien lo devuelva.
    fn new(input: HANDLE, mode: u32) -> Restore {
        *QUIET.lock().unwrap_or_else(PoisonError::into_inner) = Some((input as usize, mode));
        // SAFETY: `on_ctrl` es una funcion del programa, con la firma que se pide.
        unsafe { k32::SetConsoleCtrlHandler(Some(on_ctrl), 1) };
        Restore(input, mode)
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        // SAFETY: el handle es el que acepto `GetConsoleMode`; un modo que ya tuvo.
        unsafe { k32::SetConsoleMode(self.0, self.1) };
        // SAFETY: el mismo manejador que se puso.
        unsafe { k32::SetConsoleCtrlHandler(Some(on_ctrl), 0) };
        *QUIET.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

fn read_from(input: HANDLE) -> io::Result<Secret> {
    let mut mode = 0;
    // SAFETY: `mode` es escribible; un handle que no sea de consola solo hace que falle.
    if unsafe { k32::GetConsoleMode(input, &mut mode) } == 0 {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "the input is not a console"));
    }
    let quiet = (mode & !k32::ENABLE_ECHO_INPUT) | k32::ENABLE_LINE_INPUT | k32::ENABLE_PROCESSED_INPUT;
    let _restore = Restore::new(input, mode);
    // SAFETY: el mismo handle de consola.
    if unsafe { k32::SetConsoleMode(input, quiet) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // Tamano fijo: un vector que creciera dejaria copias sin borrar.
    let mut wide = [0u16; MAX_SECRET];
    let done = line(&mut wide, |free| {
        let mut read = 0;
        // SAFETY: `free` es escribible en `free.len()` unidades, que caben en 32 bits, y `read` tambien.
        let ok = unsafe { k32::ReadConsoleW(input, free.as_mut_ptr(), free.len() as u32, &mut read, std::ptr::null()) };
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(read as usize) }
    });
    let out = done.and_then(|end| utf8(&wide[..end]));
    crate::memory::wipe_words(&mut wide);
    out
}

/// Junta en `wide` lo que da `read` hasta el fin de linea, y dice donde acaba lo tecleado. Lo que
/// no cabe se lee hasta el final y se tira: si quedara, lo leeria el interprete de ordenes, a la
/// vista y con su historial.
fn line(wide: &mut [u16; MAX_SECRET], mut read: impl FnMut(&mut [u16]) -> io::Result<usize>) -> io::Result<usize> {
    let (mut len, mut long) = (0, false);
    loop {
        if len == wide.len() {
            (len, long) = (0, true);
        }
        let free = &mut wide[len..];
        let got = read(free)?.min(free.len());
        if got == 0 {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "reading was cancelled"));
        }
        let start = len;
        len += got;
        if wide[start..len].contains(&u16::from(b'\n')) {
            let end = wide[..len].iter().position(|&c| c == u16::from(b'\r') || c == u16::from(b'\n'));
            return end.filter(|_| !long).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "the line is too long"));
        }
    }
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
    use std::collections::VecDeque;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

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

    #[test]
    fn una_linea_larga_se_lee_entera_antes_de_rechazarla() {
        let mut typed: VecDeque<u16> = format!("{}\r\nsiguiente", "a".repeat(3 * MAX_SECRET)).encode_utf16().collect();
        let mut wide = [0; MAX_SECRET];
        // Como la consola: como mucho una linea por lectura.
        let read = |free: &mut [u16]| {
            let mut n = 0;
            while n < free.len() {
                let Some(c) = typed.pop_front() else { break };
                free[n] = c;
                n += 1;
                if c == u16::from(b'\n') {
                    break;
                }
            }
            Ok(n)
        };
        assert_eq!(line(&mut wide, read).err().unwrap().kind(), io::ErrorKind::InvalidData);
        assert_eq!(String::from_utf16(typed.make_contiguous()).unwrap(), "siguiente");
    }

    fn console_mode(console: &std::fs::File) -> u32 {
        let mut mode = 0;
        // SAFETY: `mode` es escribible.
        assert_ne!(unsafe { k32::GetConsoleMode(console.as_raw_handle().cast(), &mut mode) }, 0);
        mode
    }

    /// Ctrl+C mientras se teclea: el proceso muere y la consola recupera el eco. La prueba se vuelve
    /// a lanzar en una consola propia y sin ventana, para que la senal no llegue a nadie mas.
    #[test]
    #[allow(clippy::disallowed_methods)] // en pruebas no hay renderers en creacion
    fn ctrl_c_no_deja_la_consola_sin_eco() {
        const ROLE: &str = "SILLAR_PRUEBA_CONSOLA";
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let name = "terminal::windows::tests::ctrl_c_no_deja_la_consola_sin_eco";
        let again = |role: &str| {
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.args([name, "--exact", "--test-threads=1"]).env(ROLE, role).stdin(Stdio::null()).stdout(Stdio::null());
            c
        };
        let console = || std::fs::OpenOptions::new().read(true).write(true).open("CONIN$").unwrap();
        match std::env::var(ROLE).as_deref() {
            Ok("lee") => drop(read_from(console().as_raw_handle().cast())),
            Ok("mira") => {
                let input = console();
                let before = console_mode(&input);
                assert_ne!(before & k32::ENABLE_ECHO_INPUT, 0);
                // Que quien lee no herede que se ignore.
                // SAFETY: sin manejador, solo cambia como trata Ctrl+C este proceso.
                unsafe { k32::SetConsoleCtrlHandler(None, 0) };
                let mut reader = again("lee").spawn().unwrap();
                let start = Instant::now();
                while console_mode(&input) & k32::ENABLE_ECHO_INPUT != 0 && start.elapsed() < Duration::from_secs(20) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert_eq!(console_mode(&input) & k32::ENABLE_ECHO_INPUT, 0, "no llego a silenciarla");
                // SAFETY: lo mismo que arriba.
                unsafe { k32::SetConsoleCtrlHandler(None, 1) };
                assert_ne!(k32::GenerateConsoleCtrlEvent(0, 0), 0);
                assert!(!reader.wait().unwrap().success(), "Ctrl+C no lo ha parado");
                assert_eq!(console_mode(&input), before);
            }
            _ => assert!(again("mira").creation_flags(CREATE_NO_WINDOW).status().unwrap().success()),
        }
    }
}
