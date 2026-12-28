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

/// Pagina de x64 y ARM64: a ella se redondea el tamano de una seccion.
const PAGE: usize = 4096;

/// Si la vista de `m` sigue despues de `region` bytes.
fn continues(m: &SharedMemory, region: usize) -> bool {
    let mut info = std::mem::MaybeUninit::<k32::MEMORY_BASIC_INFORMATION>::zeroed();
    let past = m.ptr.as_ptr().wrapping_add(region);
    // SAFETY: `VirtualQuery` solo consulta la direccion, sea lo que sea; `info` es escribible.
    let n = unsafe { k32::VirtualQuery(past.cast(), info.as_mut_ptr(), size_of::<k32::MEMORY_BASIC_INFORMATION>()) };
    // SAFETY: a cero es un valor valido, y si no fallo esta relleno.
    n != 0 && unsafe { info.assume_init() }.AllocationBase == m.ptr.as_ptr().cast()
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
    let info = unsafe { info.assume_init() };
    // Una seccion solo reservada (`SEC_RESERVE`) no se puede leer: no cuenta. Lo comprometido de una
    // seccion no se descompromete mientras este mapeada.
    let region = if info.State == k32::MEM_COMMIT { info.RegionSize } else { 0 };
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

    /// Recoge una region que el proceso de `peer` dejo para el broker (la compartio consigo mismo con
    /// [`share_with`](Self::share_with)): la quita de su tabla y se queda con un handle que solo
    /// permite leerla. `value` y `len` los dice un proceso hostil: si no es una seccion de ese tamano
    /// (en paginas, ni mayor ni menor) y comprometida, se cierra y no se usa. `value` solo se busca en
    /// la tabla de `peer`. Quien la creo puede tener aun una vista escribible: se lee con copias.
    pub fn take_from(peer: Peer<'_>, value: SharedHandle, len: usize) -> io::Result<SharedMemory> {
        // Los de una tabla son numeros pequenos. Los seudo-handles (negativos) no estan en ella: se
        // resolverian contra este proceso o este hilo.
        let raw = match i32::try_from(value.0) {
            Ok(v) if v > 0 => v as usize as w32::HANDLE,
            _ => return Err(io::Error::from(io::ErrorKind::InvalidInput)),
        };
        let mut out: w32::HANDLE = std::ptr::null_mut();
        // SAFETY: `peer` es un proceso vivo para el que se tiene PROCESS_DUP_HANDLE; `raw` se busca en
        // su tabla, no en la de este, y lo que salga es un handle nuevo de este proceso. El de alli se
        // cierra tambien si la llamada falla.
        w32::check(unsafe {
            k32::DuplicateHandle(peer.0.as_raw_handle(), raw, k32::GetCurrentProcess(), &mut out, k32::FILE_MAP_READ, 0, k32::DUPLICATE_CLOSE_SOURCE)
        })?;
        let handle = w32::owned_or_null(out)?;
        if len == 0 || len > MAX_SHARED_BYTES {
            return Err(size_error());
        }
        // Solo una seccion se deja mapear.
        let (ptr, region) = map(&handle, SharedAccess::ReadOnly)?;
        let m = SharedMemory { os: handle, ptr, len, access: SharedAccess::ReadOnly };
        // Una mayor retendria mas memoria de la que se le cuenta a quien la manda: ni lo comprometido
        // pasa de `len` ni la vista sigue despues (seccion reservada a medias, imagen de un ejecutable).
        if region != len.next_multiple_of(PAGE) || continues(&m, region) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "la seccion no mide lo anunciado"));
        }
        Ok(m)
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
    use super::super::{FrozenMemory, MAX_SHARED_BYTES, Peer, SharedAccess, SharedHandle, SharedMemory};
    use crate::w32::{self, k32};
    use std::os::windows::io::AsRawHandle;

    /// Un proceso hijo que no hace nada (espera en su entrada), sin consola.
    struct Child(std::process::Child);

    impl Child {
        #[allow(clippy::disallowed_methods)] // solo la prueba: un proceso cualquiera con su tabla de handles
        fn idle() -> Child {
            use std::os::windows::process::CommandExt;
            use std::process::Stdio;
            let child = std::process::Command::new("cmd")
                .args(["/d", "/q", "/c", "pause"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .creation_flags(0x0800_0000)
                .spawn()
                .unwrap();
            Child(child)
        }

        fn peer(&self) -> Peer<'_> {
            Peer::process(std::os::windows::io::AsHandle::as_handle(&self.0))
        }

        /// Pone en la tabla del hijo un duplicado de `handle` (de este proceso).
        fn give(&self, handle: w32::HANDLE) -> SharedHandle {
            let mut out: w32::HANDLE = std::ptr::null_mut();
            // SAFETY: handles validos; el destino recibe uno nuevo.
            let ok = unsafe { k32::DuplicateHandle(k32::GetCurrentProcess(), handle, self.0.as_raw_handle(), &mut out, 0, 0, k32::DUPLICATE_SAME_ACCESS) };
            w32::check(ok).unwrap();
            SharedHandle(out as usize as u64)
        }

        /// Una seccion de `len` bytes en su tabla, con todos los derechos.
        fn section(&self, len: usize) -> SharedHandle {
            let m = SharedMemory::create(len).unwrap();
            m.write(0, b"dentro").unwrap();
            self.give(m.os.as_raw_handle())
        }
    }

    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Lo que un hijo hostil puede decir en vez de una seccion suya: nada de ello se toma.
    #[test]
    fn only_a_committed_section_of_that_size_is_taken() {
        let child = Child::idle();
        let take = |value, len| SharedMemory::take_from(child.peer(), value, len);
        let h = child.section(8000);
        let got = take(h, 8000).unwrap();
        let mut b = [0u8; 6];
        got.read(0, &mut b).unwrap();
        assert_eq!(&b, b"dentro");
        // Aunque alli tuviera todos los derechos, aqui solo se lee, y asi se pasa.
        assert!(got.write(0, b"x").is_err());
        let again = got.share_with(Peer::this_process(), SharedAccess::ReadOnly).unwrap();
        assert!(SharedMemory::open_received(again, 8000, SharedAccess::ReadWrite).is_err());
        // Ya cerrado alli: no se toma dos veces.
        assert!(take(h, 8000).is_err());
        // Tamano mentido: menor, mayor, nulo o imposible. Se cierra tambien entonces.
        for (real, said) in [(4096, 4097), (4096, 1 << 20), (1 << 20, 4096), (8192, 4096), (4096, 0), (4096, MAX_SHARED_BYTES + 1)] {
            let h = child.section(real);
            assert!(take(h, said).is_err(), "{real} dicho {said}");
            assert!(take(h, real).is_err(), "seguia abierta");
        }
        // Valores que no son nada, y los seudo-handles (proceso, hilo...).
        for bad in [0, 3, 0x7fff_fff0, u64::from(u32::MAX), u64::MAX, u64::MAX - 1, u64::MAX - 5] {
            assert!(take(SharedHandle(bad), 16).is_err(), "{bad:x}");
        }
        // De otro tipo: un archivo, este proceso y un evento.
        let file = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
        assert!(take(child.give(file.as_raw_handle()), 4096).is_err());
        assert!(take(child.give(k32::GetCurrentProcess()), 4096).is_err());
        // SAFETY: evento sin nombre ni atributos.
        let event = w32::owned_or_null(unsafe { k32::CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) }).unwrap();
        assert!(take(child.give(event.as_raw_handle()), 4096).is_err());
        // Una tuberia, y la imagen de un ejecutable (su primera zona es una pagina de cabeceras).
        let (pipe, _keep) = std::io::pipe().unwrap();
        assert!(take(child.give(std::os::windows::io::AsRawHandle::as_raw_handle(&pipe)), 4096).is_err());
        // SAFETY: handle de archivo valido; seccion sin nombre (`SEC_IMAGE`).
        let i = unsafe { k32::CreateFileMappingW(file.as_raw_handle(), std::ptr::null(), k32::PAGE_READONLY | 0x0100_0000, 0, 0, std::ptr::null()) };
        let image = w32::owned_or_null(i).unwrap();
        assert!(take(child.give(image.as_raw_handle()), 4096).is_err());
        // Solo reservada: no hay paginas que leer.
        // SAFETY: seccion anonima sin nombre (`SEC_RESERVE`).
        let r =
            unsafe { k32::CreateFileMappingW(w32::INVALID_HANDLE_VALUE, std::ptr::null(), k32::PAGE_READWRITE | 0x0400_0000, 0, 1 << 20, std::ptr::null()) };
        let reserved = w32::owned_or_null(r).unwrap();
        assert!(take(child.give(reserved.as_raw_handle()), 4096).is_err());
    }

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
