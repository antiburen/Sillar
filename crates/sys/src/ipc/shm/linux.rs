//! Las regiones en Linux: `memfd` sellados. Todas llevan sellos contra acortarse y agrandarse (si
//! no, quien la recibe podria matar al otro con `SIGBUS`); la de solo lectura se entrega como un
//! descriptor `O_RDONLY` de un archivo `0400`, y la congelada va ademas sellada contra la
//! escritura, que quien la recibe puede comprobar.
//!
//! El descriptor no viaja en el mensaje: ver [`handoff`](super::super::handoff).

use super::super::handoff::{self, Outbox};
use super::{FrozenMemory, MAX_SHARED_BYTES, Peer, SharedAccess, SharedHandle, SharedMemory, size_error};
use sillar_sys_ffi::linux as libc;
use std::fs::{File, Permissions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::ptr::NonNull;

/// Sellos de toda region propia: el tamano no cambia y no se quitan.
const SIZE_SEALS: i32 = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;

/// El archivo que hay detras; `None` en una region recibida, que cierra su descriptor al mapearla.
pub(super) type Backing = Option<File>;

/// Con quien se comparte.
#[derive(Clone, Copy)]
pub(in crate::ipc) enum PeerProcess<'a> {
    Here,
    /// El hijo de un canal, por su bandeja de salida.
    Child(&'a Outbox),
    /// El otro extremo de un hijo: no se le comparte nada.
    Browser,
}

impl std::fmt::Debug for PeerProcess<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            PeerProcess::Here => "Here",
            PeerProcess::Child(_) => "Child",
            PeerProcess::Browser => "Browser",
        })
    }
}

pub(super) fn this_process() -> PeerProcess<'static> {
    PeerProcess::Here
}

/// Una region anonima vacia a la que solo su creador puede poner sellos.
fn memfd() -> io::Result<File> {
    let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
    let create = |flags| {
        // SAFETY: nombre terminado en NUL.
        libc::check(unsafe { libc::memfd_create(c"sillar".as_ptr(), flags) })
    };
    // Sin permiso de ejecucion donde el nucleo lo conoce (6.3).
    let fd = match create(flags | libc::MFD_NOEXEC_SEAL) {
        Err(e) if e.raw_os_error() == Some(libc::EINVAL) => create(flags),
        r => r,
    }?;
    // SAFETY: descriptor recien creado y sin otro dueno.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) }.into())
}

/// Los sellos puestos; error `EINVAL` en un archivo que no es de memoria.
fn seals(file: &File) -> io::Result<i32> {
    // SAFETY: descriptor vivo; `F_GET_SEALS` no lee mas argumentos.
    libc::check(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GET_SEALS) })
}

/// Deja `file` de solo lectura para quien no sea su dueno y con los sellos `seals`.
fn seal(file: &File, seals: i32) -> io::Result<()> {
    file.set_permissions(Permissions::from_mode(0o400))?;
    // SAFETY: descriptor vivo; `F_ADD_SEALS` recibe un entero.
    libc::check(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seals) })?;
    Ok(())
}

/// Otra apertura del mismo archivo, de solo lectura y con su propia posicion.
pub(crate) fn read_only(file: &File) -> io::Result<File> {
    File::open(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

fn map(file: &File, len: usize, access: SharedAccess) -> io::Result<NonNull<u8>> {
    let prot = match access {
        SharedAccess::ReadOnly => libc::PROT_READ,
        SharedAccess::ReadWrite => libc::PROT_READ | libc::PROT_WRITE,
    };
    // SAFETY: sin direccion fija no toca nada de lo que ya hay; el nucleo comprueba que el
    // descriptor permita `prot`.
    let p = unsafe { libc::mmap(std::ptr::null_mut(), len, prot, libc::MAP_SHARED, file.as_raw_fd(), 0) };
    if p == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    NonNull::new(p.cast()).ok_or_else(|| io::ErrorKind::OutOfMemory.into())
}

/// # Safety
/// `ptr..ptr + len` ha de ser una vista mapeada que nadie mas usa.
pub(super) unsafe fn unmap(ptr: NonNull<u8>, len: usize) {
    // SAFETY: lo garantiza quien llama.
    unsafe { libc::munmap(ptr.as_ptr().cast(), len) };
}

/// Si solo el administrador puede cambiar el archivo (y este proceso no lo es).
fn only_root_writes(meta: &std::fs::Metadata) -> bool {
    meta.uid() == 0 && libc::geteuid() != 0 && meta.mode() & 0o022 == 0
}

/// Una copia sellada contra la escritura de los `len` primeros bytes de `source`.
pub(crate) fn frozen_copy(source: impl Read, len: usize) -> io::Result<File> {
    let mut copy = memfd()?;
    if io::copy(&mut source.take(len as u64), &mut copy)? != len as u64 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "el archivo se ha acortado al copiarlo"));
    }
    seal(&copy, libc::F_SEAL_WRITE | SIZE_SEALS)?;
    read_only(&copy)
}

/// Mapea lo recibido tras comprobar que no puede hacer fallar a este proceso: que tiene `len` bytes
/// y que no puede perderlos. Cierra el descriptor. Solo se usan llamadas que un proceso aislado
/// conserva (`lseek`, `fcntl`, `mmap`).
fn adopt(file: File, len: usize, access: SharedAccess) -> io::Result<SharedMemory> {
    if (&file).seek(SeekFrom::End(0))? < len as u64 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "la region es menor que lo anunciado"));
    }
    match seals(&file) {
        Ok(s) if s & SIZE_SEALS == SIZE_SEALS => {}
        Ok(_) => return Err(io::Error::new(io::ErrorKind::InvalidData, "region sin sellar")),
        // Un archivo de verdad (una fuente del sistema), que solo se lee.
        Err(e) if e.raw_os_error() == Some(libc::EINVAL) && access == SharedAccess::ReadOnly => {}
        Err(e) => return Err(e),
    }
    let ptr = map(&file, len, access)?;
    Ok(SharedMemory { os: None, ptr, len, access })
}

fn take(value: SharedHandle, len: usize) -> io::Result<File> {
    if len == 0 || len > MAX_SHARED_BYTES {
        return Err(size_error());
    }
    handoff::take(value.0).map(File::from)
}

impl SharedMemory {
    /// Crea una region anonima de `len` bytes (a cero) con acceso de lectura y escritura.
    pub fn create(len: usize) -> io::Result<SharedMemory> {
        if len == 0 || len > MAX_SHARED_BYTES {
            return Err(size_error());
        }
        let file = memfd()?;
        file.set_len(len as u64)?;
        seal(&file, SIZE_SEALS)?;
        let ptr = map(&file, len, SharedAccess::ReadWrite)?;
        Ok(SharedMemory { os: Some(file), ptr, len, access: SharedAccess::ReadWrite })
    }

    /// Otro descriptor de una region creada aqui, con sus mismos derechos, para quien no es un hijo y lo
    /// recibe por su propio protocolo (el compositor de ventanas).
    pub(crate) fn descriptor(&self) -> io::Result<OwnedFd> {
        let file = self.os.as_ref().ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "una region recibida no se vuelve a compartir"))?;
        Ok(file.try_clone()?.into())
    }

    /// El contenido de un archivo entero en solo lectura. Si solo el administrador puede escribirlo,
    /// sus paginas son las de la cache del sistema; si no, se copia: cualquiera podria acortarlo y
    /// matar con `SIGBUS` a quien lo lee.
    pub fn from_file(file: &File) -> io::Result<SharedMemory> {
        let meta = file.metadata()?;
        let len = usize::try_from(meta.len()).unwrap_or(usize::MAX);
        if !meta.is_file() || len == 0 || len > MAX_SHARED_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "tamano de archivo fuera de limites"));
        }
        // Una apertura propia: desde el principio, y sin permiso de escritura que repartir.
        let source = read_only(file)?;
        let backing = if only_root_writes(&meta) && seals(&source).is_err() { source } else { frozen_copy(source, len)? };
        let ptr = map(&backing, len, SharedAccess::ReadOnly)?;
        Ok(SharedMemory { os: Some(backing), ptr, len, access: SharedAccess::ReadOnly })
    }

    /// Toma la region de la ficha `value`, llegada por el canal (o compartida por este mismo
    /// proceso). La ficha se gasta aunque haya error.
    pub fn open_received(value: SharedHandle, len: usize, access: SharedAccess) -> io::Result<SharedMemory> {
        adopt(take(value, len)?, len, access)
    }

    /// Deja un descriptor de la region, con solo los derechos de `access`, para `peer`, y devuelve su
    /// ficha: viaja por el canal delante del siguiente mensaje que se envie. Una region recibida no
    /// se vuelve a compartir.
    pub fn share_with(&self, peer: Peer<'_>, access: SharedAccess) -> io::Result<SharedHandle> {
        if access == SharedAccess::ReadWrite && self.access != SharedAccess::ReadWrite {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "no se puede ampliar el acceso"));
        }
        let file = self.os.as_ref().ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "una region recibida no se vuelve a compartir"))?;
        let fd: OwnedFd = match access {
            SharedAccess::ReadOnly => read_only(file)?.into(),
            SharedAccess::ReadWrite => file.try_clone()?.into(),
        };
        match peer.0 {
            PeerProcess::Here => handoff::share_here(fd),
            PeerProcess::Child(outbox) => outbox.push(fd),
            PeerProcess::Browser => Err(io::Error::new(io::ErrorKind::PermissionDenied, "un hijo no comparte con el navegador")),
        }
        .map(SharedHandle)
    }
}

impl FrozenMemory {
    /// Mapea `path` entero en solo lectura, de forma que su contenido no cambie mientras viva
    /// (ver [`SharedMemory::from_file`]).
    pub fn open_file(path: &Path) -> io::Result<FrozenMemory> {
        let m = SharedMemory::from_file(&File::open(path)?)?;
        Ok(FrozenMemory { m, _file: None })
    }

    /// La region que el broker congelo con [`FrozenMemory::open_file`] y compartio con
    /// [`FrozenMemory::share_with`]. Si es memoria, se comprueba que este sellada contra la
    /// escritura; si es un archivo del sistema, que no cambie es promesa de quien envia, que es
    /// quien lanzo este proceso.
    pub fn from_broker(value: SharedHandle, len: usize) -> io::Result<FrozenMemory> {
        let file = take(value, len)?;
        if seals(&file).is_ok_and(|s| s & libc::F_SEAL_WRITE == 0) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "la region puede cambiar"));
        }
        let m = adopt(file, len, SharedAccess::ReadOnly)?;
        Ok(FrozenMemory { m, _file: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lo que puede cambiar otro usuario no se mapea: se copia, y la copia no sigue al archivo.
    #[test]
    fn a_user_file_is_frozen_as_a_copy() {
        let path = std::env::temp_dir().join(format!("sillar-congelado-{}", std::process::id()));
        std::fs::write(&path, b"fijo").unwrap();
        let frozen = FrozenMemory::open_file(&path).unwrap();
        std::fs::write(&path, b"").unwrap();
        assert_eq!(frozen.as_ref(), b"fijo");
        let h = frozen.share_with(Peer::this_process()).unwrap();
        assert_eq!(FrozenMemory::from_broker(h, 4).unwrap().as_ref(), b"fijo");
        // Leido a medias por quien lo abrio, se toma entero.
        std::fs::write(&path, b"entero").unwrap();
        let mut file = File::open(&path).unwrap();
        file.seek(SeekFrom::Start(3)).unwrap();
        let mut all = [0u8; 6];
        SharedMemory::from_file(&file).unwrap().read(0, &mut all).unwrap();
        assert_eq!(&all, b"entero");
        std::fs::remove_file(&path).unwrap();
        for carpeta in [std::env::temp_dir(), "/etc".into()] {
            let e = SharedMemory::from_file(&File::open(carpeta).unwrap()).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput, "una carpeta: {e}");
        }
    }

    #[test]
    fn a_region_that_can_still_change_is_not_frozen() {
        let m = SharedMemory::create(16).unwrap();
        let h = m.share_with(Peer::this_process(), SharedAccess::ReadOnly).unwrap();
        assert_eq!(FrozenMemory::from_broker(h, 16).err().unwrap().kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn a_token_is_spent_once_and_a_received_region_is_not_shared_again() {
        let m = SharedMemory::create(16).unwrap();
        let h = m.share_with(Peer::this_process(), SharedAccess::ReadWrite).unwrap();
        let theirs = SharedMemory::open_received(h, 16, SharedAccess::ReadWrite).unwrap();
        assert_eq!(SharedMemory::open_received(h, 16, SharedAccess::ReadWrite).err().unwrap().kind(), io::ErrorKind::NotFound);
        assert_eq!(SharedMemory::open_received(SharedHandle(1), 16, SharedAccess::ReadOnly).err().unwrap().kind(), io::ErrorKind::NotFound);
        assert_eq!(theirs.share_with(Peer::this_process(), SharedAccess::ReadOnly).unwrap_err().kind(), io::ErrorKind::Unsupported);
    }
}
