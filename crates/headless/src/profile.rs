//! El perfil de una sesion sin ventana: una carpeta nueva en la de temporales, que se borra al salir.
//! La de una sesion que se corto se borra en la siguiente.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

const PREFIX: &str = "sillar-headless-";
/// El archivo que la sesion mantiene tomado mientras vive.
const LOCK: &str = "lock";

pub(crate) struct Temporary {
    dir: PathBuf,
    lock: Option<File>,
}

impl Temporary {
    pub fn create() -> io::Result<Temporary> {
        Temporary::create_in(&std::env::temp_dir())
    }

    fn create_in(base: &Path) -> io::Result<Temporary> {
        sweep(base);
        let dir = base.join(format!("{PREFIX}{:016x}", sillar_sys::random::u64()?));
        private_dir(&dir)?;
        let lock = File::create_new(dir.join(LOCK))?;
        lock.try_lock()?;
        Ok(Temporary { dir, lock: Some(lock) })
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        drop(self.lock.take());
        // Un proceso que se esta cerrando puede tener aun un archivo abierto.
        for _ in 0..50 {
            if std::fs::remove_dir_all(&self.dir).is_ok() || !self.dir.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(unix)]
fn private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(dir)
}

#[cfg(not(unix))]
fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir(dir)
}

/// Borra las carpetas de sesiones que ya no existen: las nuestras cuyo archivo nadie tiene tomado.
fn sweep(base: &Path) {
    let Ok(entries) = std::fs::read_dir(base) else { return };
    for e in entries.flatten() {
        let ours = e.file_name().to_str().is_some_and(|n| n.starts_with(PREFIX)) && e.file_type().is_ok_and(|t| t.is_dir());
        if !ours {
            continue;
        }
        let Ok(lock) = File::options().read(true).write(true).open(e.path().join(LOCK)) else { continue };
        if lock.try_lock().is_ok() {
            drop(lock);
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_profile_stays_and_an_abandoned_one_goes() {
        let base = std::env::temp_dir().join(format!("sillar-perfiles-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let live = Temporary::create_in(&base).unwrap();
        let left = base.join(format!("{PREFIX}abandonado"));
        let foreign = base.join(format!("{PREFIX}sin-marca"));
        std::fs::create_dir_all(&left).unwrap();
        std::fs::write(left.join(LOCK), "").unwrap();
        std::fs::create_dir_all(&foreign).unwrap();
        let second = Temporary::create_in(&base).unwrap();
        assert!(live.path().is_dir() && !left.exists() && foreign.is_dir());
        let gone = [live.path().to_path_buf(), second.path().to_path_buf()];
        drop((live, second));
        assert!(gone.iter().all(|d| !d.exists()));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
