//! Linux: un secreto en un archivo que solo lee su usuario, y en memoria fuera de los volcados. Que se guarda y que
//! se hace cuando algo falla lo decide quien llama (`sillar-crypto`).

use std::fs::{DirBuilder, File, Metadata, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;

use sillar_sys_ffi::linux as libc;

/// Bytes de un secreto.
pub const LEN: usize = 32;
/// Una pagina: `mmap` y `madvise` redondean a la del sistema si es mayor.
const PAGE: usize = 4096;

/// [`LEN`] bytes en una pagina propia: no sale en los volcados de memoria, un proceso hijo la ve a cero y se borra al
/// soltarla.
pub struct Locked(NonNull<u8>);

// SAFETY: la pagina es solo de este valor; se lee y se escribe a traves de `&self` y `&mut self`.
unsafe impl Send for Locked {}
// SAFETY: como arriba: con `&self` solo se lee.
unsafe impl Sync for Locked {}

impl Locked {
    /// A cero. Falla si no se puede dejar fuera de los volcados.
    pub fn new() -> io::Result<Locked> {
        let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
        // SAFETY: sin direccion fija no toca nada de lo que ya hay.
        let p = unsafe { libc::mmap(std::ptr::null_mut(), PAGE, libc::PROT_READ | libc::PROT_WRITE, flags, -1, 0) };
        if p == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let locked = Locked(NonNull::new(p.cast()).ok_or(ErrorKind::OutOfMemory)?);
        for advice in [libc::MADV_DONTDUMP, libc::MADV_WIPEONFORK] {
            // SAFETY: la pagina entera de este `mmap`; los dos consejos no cambian lo que se lee en este proceso.
            libc::check(unsafe { libc::madvise(p, PAGE, advice) })?;
        }
        Ok(locked)
    }

    pub fn bytes(&self) -> &[u8; LEN] {
        // SAFETY: la pagina vive lo que `self`, mide mas de `LEN` y esta iniciada (a cero al nacer).
        unsafe { self.0.cast::<[u8; LEN]>().as_ref() }
    }

    pub fn bytes_mut(&mut self) -> &mut [u8; LEN] {
        // SAFETY: como en `bytes`, y `&mut self` hace el acceso exclusivo.
        unsafe { self.0.cast::<[u8; LEN]>().as_mut() }
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        crate::memory::wipe(self.bytes_mut());
        // SAFETY: la pagina de `new`, que nadie mas tiene.
        unsafe { libc::munmap(self.0.as_ptr().cast(), PAGE) };
    }
}

/// Del usuario de este proceso, del tipo pedido y sin permisos de grupo ni de otros.
fn check(meta: &Metadata, dir: bool) -> io::Result<()> {
    let why = if dir && !meta.is_dir() {
        "no es una carpeta"
    } else if !dir && !meta.is_file() {
        "no es un archivo corriente"
    } else if meta.uid() != libc::geteuid() {
        "es de otro usuario"
    } else if meta.mode() & 0o077 != 0 {
        "tiene permisos para el grupo o para otros"
    } else {
        return Ok(());
    };
    Err(io::Error::new(ErrorKind::PermissionDenied, why))
}

/// La carpeta `dir` (no un enlace), solo del usuario: la crea (0700) si falta. No cambia la que ya estaba.
pub fn private_dir(dir: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(0o700).create(dir) {
        // La mascara del proceso puede haber quitado permisos del usuario.
        Ok(()) => std::fs::set_permissions(dir, Permissions::from_mode(0o700))?,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    check(&std::fs::symlink_metadata(dir)?, true)
}

/// Deja en disco las entradas de `dir`.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Lee en `out` el archivo `path`, que ha de medir justo eso; `false` si no esta. Un enlace, otro tipo de archivo,
/// otro dueno, permisos de mas u otro tamano son un error.
pub fn read_private(path: &Path, out: &mut [u8]) -> io::Result<bool> {
    // Sin esperar: una tuberia con ese nombre no para el arranque.
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK as i32).open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    check(&meta, false)?;
    if meta.len() != out.len() as u64 {
        return Err(io::Error::new(ErrorKind::InvalidData, "no tiene el tamano que debe"));
    }
    (&file).read_exact(out)?;
    Ok(true)
}

/// Crea `path` con `data` (0600), entero o nada y ya en disco, sin pisar nunca: si ya esta (otro arranque se ha
/// adelantado), `Ok` y queda el suyo. Falla donde los permisos no son del archivo o no hay enlaces duros.
pub fn create_private(path: &Path, data: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or(ErrorKind::InvalidInput)?;
    let mut temp = path.as_os_str().to_os_string();
    temp.push(format!(".{:016x}.tmp", crate::random::u64()?));
    let temp = PathBuf::from(temp);
    let file = OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(&temp)?;
    // El enlace duro, al reves que un renombrado, no sustituye al que hubiera.
    let done = write_new(&file, data).and_then(|()| match std::fs::hard_link(&temp, path) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    });
    let _ = std::fs::remove_file(&temp);
    done.and_then(|()| sync_dir(dir))
}

fn write_new(mut file: &File, data: &[u8]) -> io::Result<()> {
    // Donde los permisos son del montaje y no del archivo, `chmod` falla o no hace nada.
    file.set_permissions(Permissions::from_mode(0o600))?;
    let meta = file.metadata()?;
    check(&meta, false)?;
    if meta.mode() & 0o777 != 0o600 {
        return Err(io::Error::new(ErrorKind::Unsupported, "el sistema de archivos no guarda los permisos"));
    }
    file.write_all(data)?;
    file.sync_all()
}
