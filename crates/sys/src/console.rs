//! La consola de quien lanzo un programa sin consola propia (subsistema de ventanas) y la salida
//! que un protocolo se reserva para si.

use std::fs::File;
use std::io;

#[cfg(windows)]
mod os {
    use crate::w32::HANDLE;

    const STD_OUTPUT: u32 = -11i32 as u32;
    const STD_ERROR: u32 = -12i32 as u32;
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_READ_WRITE: u32 = 0x3;
    const OPEN_EXISTING: u32 = 3;
    const INVALID: isize = -1;

    #[link(name = "kernel32", kind = "raw-dylib")]
    unsafe extern "system" {
        safe fn GetStdHandle(which: u32) -> HANDLE;
        safe fn SetStdHandle(which: u32, handle: HANDLE) -> i32;
        safe fn AttachConsole(process: u32) -> i32;
        fn CreateFileW(name: *const u16, access: u32, share: u32, sa: *const u8, disposition: u32, flags: u32, template: HANDLE) -> HANDLE;
    }

    fn open_console() -> Option<HANDLE> {
        let name: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
        // SAFETY: nombre terminado en NUL que vive durante la llamada; sin atributos ni plantilla.
        let h = unsafe {
            CreateFileW(name.as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut())
        };
        (h as isize != INVALID).then_some(h)
    }

    pub fn attach_parent() {
        let had = [STD_OUTPUT, STD_ERROR].map(|which| {
            let h = GetStdHandle(which);
            (which, (!h.is_null() && h as isize != INVALID).then_some(h))
        });
        if had.iter().all(|(_, h)| h.is_some()) || AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        // Lo redirigido a un archivo o a una tuberia se queda como estaba.
        for (which, before) in had {
            if let Some(h) = before.or_else(open_console) {
                SetStdHandle(which, h);
            }
        }
    }

    pub fn silence_stdout() {
        SetStdHandle(STD_OUTPUT, std::ptr::null_mut());
    }
}

/// Si la salida o la de errores no van a ningun sitio, las une a la consola del proceso padre,
/// cuando la tiene.
pub fn attach_parent() {
    #[cfg(windows)]
    os::attach_parent();
}

/// La salida estandar, para quien la llama y nadie mas: lo que despues escriba en ella cualquier
/// otra parte del proceso (o sus hijos) se pierde en vez de mezclarse.
pub fn take_stdout() -> io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsHandle;
        let own = File::from(io::stdout().as_handle().try_clone_to_owned()?);
        os::silence_stdout();
        Ok(own)
    }
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;
        use std::os::fd::AsRawFd;
        let own = File::from(io::stdout().as_fd().try_clone_to_owned()?);
        let nowhere = File::options().write(true).open("/dev/null")?;
        if sillar_sys_ffi::linux::dup2(nowhere.as_raw_fd(), io::stdout().as_raw_fd()) < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(own)
    }
}

#[cfg(test)]
mod tests {
    /// En un proceso hijo (la salida estandar es de todo el proceso): lo escrito por quien la toma
    /// llega a quien la redirigio, y lo que alguien imprima despues no.
    #[test]
    #[expect(clippy::disallowed_methods, reason = "la prueba se relanza a si misma: no hay renderizador que herede nada")]
    fn what_is_taken_is_the_only_thing_written() {
        const CHILD: &str = "SILLAR_PRUEBA_CONSOLA";
        if std::env::var_os(CHILD).is_some() {
            use std::io::Write as _;
            super::attach_parent();
            let mut out = super::take_stdout().unwrap();
            println!("de-otro");
            out.write_all(b"de-quien-la-toma").unwrap();
            return;
        }
        let name = "console::tests::what_is_taken_is_the_only_thing_written";
        let child = std::process::Command::new(std::env::current_exe().unwrap()).args([name, "--exact", "--nocapture"]).env(CHILD, "1").output().unwrap();
        let said = String::from_utf8_lossy(&child.stdout);
        assert!(child.status.success() && said.contains("de-quien-la-toma") && !said.contains("de-otro"), "{child:?}");
    }
}
