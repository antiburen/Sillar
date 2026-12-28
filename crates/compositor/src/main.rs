//! `sillar-compositor [--jaula DIR] [--] orden args...`: ejecuta la orden con un compositor sin pantalla,
//! carpeta de ejecucion, carpeta del usuario y sin bus de sesion propios. Ver `README.md`.

#![forbid(unsafe_code)]

#[cfg(all(target_os = "linux", feature = "pruebas"))]
fn main() -> std::process::ExitCode {
    match linux::run(std::env::args_os().skip(1).collect()) {
        Ok(code) => std::process::ExitCode::from(code),
        Err(e) => {
            eprintln!("sillar-compositor: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(all(target_os = "linux", feature = "pruebas")))]
fn main() -> std::process::ExitCode {
    eprintln!("sillar-compositor: solo en Linux y compilado con `--features pruebas`");
    std::process::ExitCode::FAILURE
}

#[cfg(all(target_os = "linux", feature = "pruebas"))]
mod linux {
    use std::ffi::OsString;
    use std::io;
    use std::os::unix::fs::DirBuilderExt;
    use std::os::unix::net::UnixListener;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const USE: &str = "uso: sillar-compositor [--jaula DIR] [--] orden args...";

    /// Una herramienta de desarrollo: no lanza procesos del navegador, lo lanza entero.
    #[expect(clippy::disallowed_methods, reason = "herramienta de pruebas, no lanza procesos del navegador")]
    fn program(path: &std::ffi::OsStr) -> Command {
        Command::new(path)
    }

    /// Carpeta nueva y solo del usuario, que se borra al soltarla.
    struct Own(PathBuf);

    impl Own {
        fn new(parent: &Path) -> io::Result<Own> {
            let dir = parent.join(format!("sillar-compositor-{}", std::process::id()));
            std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
            Ok(Own(dir))
        }

        fn sub(&self, name: &str) -> io::Result<PathBuf> {
            let dir = self.0.join(name);
            std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
            Ok(dir)
        }
    }

    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(super) fn run(mut args: Vec<OsString>) -> io::Result<u8> {
        let usage = || io::Error::new(io::ErrorKind::InvalidInput, USE);
        let mut jail = None;
        if args.first().is_some_and(|a| a == "--jaula") {
            args.remove(0);
            jail = (!args.is_empty()).then(|| PathBuf::from(args.remove(0)));
            jail.as_ref().ok_or_else(usage)?;
        }
        if args.first().is_some_and(|a| a == "--") {
            args.remove(0);
        }
        if args.is_empty() {
            return Err(usage());
        }
        match jail {
            Some(dir) => from_jail(&dir, &args),
            None => with_compositor(&args),
        }
    }

    /// Una copia de este programa en `dir`, que hace lo mismo desde alli: lo que lance hereda su perfil.
    fn from_jail(dir: &Path, args: &[OsString]) -> io::Result<u8> {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        let own = Own::new(&std::path::absolute(dir)?)?;
        let copy = own.0.join("sillar-compositor");
        std::fs::copy(std::env::current_exe()?, &copy)?;
        let status = program(copy.as_os_str()).arg("--").args(args).status()?;
        Ok(code(status))
    }

    fn with_compositor(args: &[OsString]) -> io::Result<u8> {
        let own = Own::new(&std::env::temp_dir())?;
        let (runtime, home) = (own.sub("run")?, own.sub("home")?);
        let socket = runtime.join("wayland-0");
        let listener = UnixListener::bind(&socket)?;
        std::thread::spawn(move || {
            if let Err(e) = sillar_compositor::serve(&listener) {
                eprintln!("sillar-compositor: {e}");
            }
        });
        let mut command = program(&args[0]);
        command.args(&args[1..]).env("WAYLAND_DISPLAY", &socket).env("XDG_RUNTIME_DIR", &runtime);
        // Cargo y rustup estan en la carpeta del usuario de verdad, que la orden ya no ve como suya.
        if let Some(real) = std::env::var_os("HOME").map(PathBuf::from) {
            for (variable, name) in [("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")] {
                if std::env::var_os(variable).is_none() {
                    command.env(variable, real.join(name));
                }
            }
        }
        command.env("HOME", &home);
        for (variable, name) in [("XDG_CONFIG_HOME", ".config"), ("XDG_DATA_HOME", ".local-share"), ("XDG_CACHE_HOME", ".cache")] {
            command.env(variable, home.join(name));
        }
        // Nada de la sesion del usuario: ni su X, ni su bus, ni su testigo de activacion.
        for variable in ["DISPLAY", "WAYLAND_SOCKET", "DBUS_SESSION_BUS_ADDRESS", "XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"] {
            command.env_remove(variable);
        }
        Ok(code(command.status()?))
    }

    /// El de la orden; si la mato una senal, fallo.
    fn code(status: std::process::ExitStatus) -> u8 {
        status.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1)
    }
}
