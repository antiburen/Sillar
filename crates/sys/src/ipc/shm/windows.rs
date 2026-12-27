//! Las regiones en Windows: secciones anonimas, y sus handles duplicados en el proceso que las
//! recibe.

use super::{FrozenMemory, MAX_SHARED_BYTES, Peer, SharedAccess, SharedHandle, SharedMemory, size_error};
use crate::w32::{self, k32};
use std::io;
use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::ptr::NonNull;

pub(super) type Backing = OwnedHandle;
pub(in crate::ipc) type PeerProcess<'a> = BorrowedHandle<'a>;

pub(super) fn this_process() -> BorrowedHandle<'static> {
    crate::process::current_process()
}

/// # Safety
/// `ptr` ha de ser la base de una vista mapeada que nadie mas usa.
pub(super) unsafe fn unmap(ptr: NonNull<u8>, _len: usize) {
    // SAFETY: lo garantiza quien llama.
    unsafe { k32::UnmapViewOfFile(ptr.as_ptr().cast()) };
}

impl<'a> Peer<'a> {
    /// El proceso de `handle`, que debe tener PROCESS_DUP_HANDLE.
    pub fn process(handle: BorrowedHandle<'a>) -> Peer<'a> {
        Peer(handle)
    }
}

fn map(handle: &OwnedHandle, access: SharedAccess) -> io::Result<(NonNull<u8>, usize)> {
    let flags = match access {
        SharedAccess::ReadOnly => k32::FILE_MAP_READ,
        SharedAccess::ReadWrite => k32::FILE_MAP_READ | k32::FILE_MAP_WRITE,
    };
    // SAFETY: `handle` es un handle valido; tamano 0 mapea la seccion completa.
    let p = unsafe { k32::MapViewOfFile(handle.as_raw_handle(), flags, 0, 0, 0) };
    let p = NonNull::new(p.cast::<u8>()).ok_or_else(io::Error::last_os_error)?;
    let mut info = std::mem::MaybeUninit::<k32::MEMORY_BASIC_INFORMATION>::zeroed();
    // SAFETY: `p` es una vista recien mapeada; `info` es escribible.
    let n = unsafe { k32::VirtualQuery(p.as_ptr().cast(), info.as_mut_ptr(), size_of::<k32::MEMORY_BASIC_INFORMATION>()) };
    if n == 0 {
        let e = io::Error::last_os_error();
        // SAFETY: `p` es la base de una vista mapeada arriba.
        unsafe { k32::UnmapViewOfFile(p.as_ptr().cast()) };
        return Err(e);
    }
    // SAFETY: VirtualQuery relleno la estructura.
    let region = unsafe { info.assume_init() }.RegionSize;
    Ok((p, region))
}

impl SharedMemory {
    /// Crea una region anonima de `len` bytes (a cero) con acceso de lectura y escritura.
    pub fn create(len: usize) -> io::Result<SharedMemory> {
        if len == 0 || len > MAX_SHARED_BYTES {
            return Err(size_error());
        }
        let len64 = len as u64;
        // SAFETY: seccion anonima respaldada por el archivo de paginacion, sin nombre ni herencia.
        let h = unsafe {
            k32::CreateFileMappingW(
                w32::INVALID_HANDLE_VALUE,
                std::ptr::null(),
                k32::PAGE_READWRITE | k32::SEC_COMMIT,
                (len64 >> 32) as u32,
                len64 as u32,
                std::ptr::null(),
            )
        };
        let handle = w32::owned_or_null(h)?;
        let (ptr, region) = map(&handle, SharedAccess::ReadWrite)?;
        debug_assert!(region >= len);
        Ok(SharedMemory { os: handle, ptr, len, access: SharedAccess::ReadWrite })
    }

    /// Mapea un archivo entero en solo lectura. Sus paginas son de la cache del sistema: solo
    /// ocupan memoria las que se tocan, y las comparten todos los procesos que lo mapeen.
    pub fn from_file(file: &std::fs::File) -> io::Result<SharedMemory> {
        let len = usize::try_from(file.metadata()?.len()).unwrap_or(usize::MAX);
        if len == 0 || len > MAX_SHARED_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "tamano de archivo fuera de limites"));
        }
        // SAFETY: `file` es un archivo abierto; tamano 0 abarca el archivo entero, sin nombre.
        let h = unsafe { k32::CreateFileMappingW(file.as_raw_handle(), std::ptr::null(), k32::PAGE_READONLY, 0, 0, std::ptr::null()) };
        let handle = w32::owned_or_null(h)?;
        let (ptr, region) = map(&handle, SharedAccess::ReadOnly)?;
        if region < len {
            // SAFETY: `ptr` es la base de la vista recien mapeada.
            unsafe { k32::UnmapViewOfFile(ptr.as_ptr().cast()) };
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        Ok(SharedMemory { os: handle, ptr, len, access: SharedAccess::ReadOnly })
    }

    /// Toma un handle recibido de otro proceso (que lo duplico aqui con [`share_with`]).
    /// Si `value` no es una seccion mapeable con `access` o es menor que `len`, no se toma
    /// posesion del handle y se devuelve error.
    ///
    /// [`share_with`]: Self::share_with
    pub fn open_received(value: SharedHandle, len: usize, access: SharedAccess) -> io::Result<SharedMemory> {
        if len == 0 || len > MAX_SHARED_BYTES {
            return Err(size_error());
        }
        let raw = usize::try_from(value.0).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))? as w32::HANDLE;
        if raw.is_null() || raw == w32::INVALID_HANDLE_VALUE {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        // SAFETY: se construye temporalmente para mapear; si falla se olvida sin cerrar, de modo
        // que un valor ajeno nunca se cierra por error.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        match map(&handle, access) {
            Ok((ptr, region)) if region >= len => Ok(SharedMemory { os: handle, ptr, len, access }),
            Ok((ptr, _)) => {
                // SAFETY: `ptr` es la base de la vista recien mapeada.
                unsafe { k32::UnmapViewOfFile(ptr.as_ptr().cast()) };
                std::mem::forget(handle);
                Err(io::Error::new(io::ErrorKind::InvalidData, "la seccion es menor que lo anunciado"))
            }
            Err(e) => {
                std::mem::forget(handle);
                Err(e)
            }
        }
    }

    /// Duplica el handle en el proceso de `peer` (cuyo handle debe tener PROCESS_DUP_HANDLE) con
    /// solo los derechos de `access`. El valor devuelto es valido unicamente en ese proceso.
    pub fn share_with(&self, peer: Peer<'_>, access: SharedAccess) -> io::Result<SharedHandle> {
        if access == SharedAccess::ReadWrite && self.access != SharedAccess::ReadWrite {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "no se puede ampliar el acceso"));
        }
        let rights = match access {
            SharedAccess::ReadOnly => k32::FILE_MAP_READ,
            SharedAccess::ReadWrite => k32::FILE_MAP_READ | k32::FILE_MAP_WRITE,
        };
        let mut out: w32::HANDLE = std::ptr::null_mut();
        // SAFETY: handles validos; el destino recibe un handle no heredable con `rights`.
        w32::check(unsafe { k32::DuplicateHandle(k32::GetCurrentProcess(), self.os.as_raw_handle(), peer.0.as_raw_handle(), &mut out, rights, 0, 0) })?;
        Ok(SharedHandle(out as usize as u64))
    }
}

impl FrozenMemory {
    /// Abre y mapea `path` entero en solo lectura, impidiendo que se modifique mientras viva.
    pub fn open_file(path: &std::path::Path) -> io::Result<FrozenMemory> {
        use std::os::windows::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new().read(true).share_mode(k32::FILE_SHARE_READ).open(path)?;
        let m = SharedMemory::from_file(&file)?;
        Ok(FrozenMemory { m, _file: Some(file) })
    }

    /// La seccion de un archivo que el broker abrio con [`FrozenMemory::open_file`], compartio
    /// con [`FrozenMemory::share_with`] y mantiene abierto mientras este proceso viva.
    ///
    /// **Solo para eso, y nada lo puede comprobar desde aqui**: que el contenido no cambie es
    /// promesa de quien envia. Vale para el broker porque es quien lanzo este proceso y ya puede
    /// escribir en su memoria; no vale para secciones de nadie mas.
    pub fn from_broker(value: SharedHandle, len: usize) -> io::Result<FrozenMemory> {
        let m = SharedMemory::open_received(value, len, SharedAccess::ReadOnly)?;
        Ok(FrozenMemory { m, _file: None })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{FrozenMemory, Peer, SharedAccess, SharedMemory};
    use crate::w32::{self, k32};
    use std::os::windows::io::AsRawHandle;

    /// La revision lo mostro con una vista escribible de la misma seccion: un `&[u8]` vivo
    /// cambiaba debajo. `FrozenMemory` solo existe si nadie puede escribir el archivo.
    #[test]
    fn frozen_only_while_nobody_can_write() {
        let path = std::env::temp_dir().join(format!("sillar-congelado-{}", std::process::id()));
        std::fs::write(&path, b"fijo").unwrap();
        // Abierto para escribir por otro: no se congela.
        let w = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        assert!(FrozenMemory::open_file(&path).is_err());
        drop(w);
        // Una seccion escribible del archivo (sin su handle de archivo) tampoco lo deja.
        let rw = std::fs::OpenOptions::new().read(true).write(true).open(&path).unwrap();
        // SAFETY: handle de archivo valido; seccion sin nombre de lectura y escritura.
        let h = unsafe { k32::CreateFileMappingW(rw.as_raw_handle(), std::ptr::null(), k32::PAGE_READWRITE, 0, 0, std::ptr::null()) };
        let seccion = w32::owned_or_null(h).unwrap();
        drop(rw);
        assert!(FrozenMemory::open_file(&path).is_err());
        drop(seccion);
        // Congelado: nadie lo abre para escribir, ni lo borra, mientras viva.
        let f = FrozenMemory::open_file(&path).unwrap();
        assert_eq!(f.as_ref(), b"fijo");
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
        assert!(std::fs::remove_file(&path).is_err());
        let h = f.share_with(Peer::this_process()).unwrap();
        let ro = SharedMemory::open_received(h, 4, SharedAccess::ReadOnly).unwrap();
        assert!(ro.write(0, b"x").is_err());
        drop((f, ro));
        std::fs::write(&path, b"otro").unwrap();
        std::fs::remove_file(&path).unwrap();
    }

    /// Lo que recibe quien no tiene el archivo: se presta mientras el otro lo mantiene congelado.
    #[test]
    fn a_broker_section_is_borrowed() {
        let path = std::env::temp_dir().join(format!("sillar-recibido-{}", std::process::id()));
        std::fs::write(&path, b"fuente").unwrap();
        let mine = FrozenMemory::open_file(&path).unwrap();
        let h = mine.share_with(Peer::this_process()).unwrap();
        let theirs = FrozenMemory::from_broker(h, 6).unwrap();
        assert_eq!(theirs.as_ref(), b"fuente");
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
        let h = mine.share_with(Peer::this_process()).unwrap();
        assert!(FrozenMemory::from_broker(h, 1 << 20).is_err(), "mas de lo que hay");
        drop((theirs, mine));
        std::fs::remove_file(&path).unwrap();
    }
}
