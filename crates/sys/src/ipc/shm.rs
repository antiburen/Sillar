//! Memoria compartida entre procesos: lo comun. La creacion y el reparto son de cada sistema.

use std::io;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

#[cfg(windows)]
pub(super) mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
pub(super) mod linux;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(target_os = "linux")]
pub(crate) use linux::{frozen_copy, read_only as reopen};

/// Tamano maximo de una region compartida.
pub const MAX_SHARED_BYTES: usize = 1 << 30;

/// Permisos con los que se entrega una region a otro proceso.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedAccess {
    ReadOnly,
    ReadWrite,
}

/// Valor de un handle valido dentro de otro proceso concreto. Se envia por IPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedHandle(pub u64);

/// El proceso con el que se comparte una region ([`SharedMemory::share_with`]).
#[derive(Clone, Copy, Debug)]
pub struct Peer<'a>(pub(super) os::PeerProcess<'a>);

impl Peer<'static> {
    /// Este mismo proceso.
    pub fn this_process() -> Peer<'static> {
        Peer(os::this_process())
    }
}

/// Region de memoria compartida mapeada en este proceso.
///
/// Otro proceso puede modificarla en cualquier momento, asi que la API no presta nunca
/// `&[u8]`: solo copia ([`read`](Self::read), [`write`](Self::write)) o accesos atomicos
/// alineados. El contenido leido debe validarse como hostil (puede estar a medio escribir).
pub struct SharedMemory {
    os: os::Backing,
    ptr: NonNull<u8>,
    len: usize,
    access: SharedAccess,
}

// SAFETY: la region solo se toca con copias y atomicos; el puntero es valido mientras vive
// el valor y no hay estado interno no sincronizado.
unsafe impl Send for SharedMemory {}
// SAFETY: igual que `Send`: todos los accesos son copias o atomicos.
unsafe impl Sync for SharedMemory {}

fn size_error() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "tamano de memoria compartida fuera de limites")
}

#[cfg(not(windows))]
impl SharedMemory {
    /// Aqui un hijo no puede dejar nada al broker (ver [`SharedMemory::CAN_BE_TAKEN`]).
    pub fn take_from(_: Peer<'_>, _: SharedHandle, _: usize) -> io::Result<SharedMemory> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl SharedMemory {
    /// Si un hijo puede crear una region y dejarla para que el broker la recoja con
    /// `take_from`: la comparte con su propio proceso y dice el valor.
    pub const CAN_BE_TAKEN: bool = cfg!(windows);

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn access(&self) -> SharedAccess {
        self.access
    }

    /// Inicio de la vista para quien copia directamente de ella: `sillar-sys-gpu` sube texturas desde aqui, y por eso es
    /// `pub` y `#[doc(hidden)]`. El rango se comprueba antes con [`Self::check_range`]; leer por el puntero exige `unsafe`.
    #[doc(hidden)]
    pub fn base_ptr(&self) -> *const u8 {
        self.ptr.as_ptr()
    }

    /// Error si `n` bytes desde `offset` se salen de la vista.
    #[doc(hidden)]
    pub fn check_range(&self, offset: usize, n: usize) -> io::Result<()> {
        self.range(offset, n)
    }

    fn range(&self, offset: usize, n: usize) -> io::Result<()> {
        match offset.checked_add(n) {
            Some(end) if end <= self.len => Ok(()),
            _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "fuera de la region compartida")),
        }
    }

    /// Copia `dst.len()` bytes desde `offset`.
    pub fn read(&self, offset: usize, dst: &mut [u8]) -> io::Result<()> {
        self.range(offset, dst.len())?;
        // SAFETY: el rango esta dentro de la vista mapeada (comprobado) y `dst` no la solapa.
        // Otro proceso puede escribir a la vez: el resultado puede estar mezclado, pero la
        // memoria es siempre legible mientras la vista exista.
        unsafe { copiar_desde(self.ptr.as_ptr().add(offset), dst) };
        Ok(())
    }

    /// Copia `src` a partir de `offset`. Falla si la region es de solo lectura.
    pub fn write(&self, offset: usize, src: &[u8]) -> io::Result<()> {
        if self.access != SharedAccess::ReadWrite {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "region de solo lectura"));
        }
        self.range(offset, src.len())?;
        // SAFETY: rango comprobado, vista escribible y `src` no la solapa.
        unsafe { copiar_hacia(src, self.ptr.as_ptr().add(offset)) };
        Ok(())
    }

    /// Lectura atomica de un `u32` alineado.
    pub fn load_u32(&self, offset: usize) -> io::Result<u32> {
        Ok(self.atomic32(offset)?.load(Ordering::Acquire))
    }

    /// Lectura atomica de un `u64` alineado.
    pub fn load_u64(&self, offset: usize) -> io::Result<u64> {
        Ok(self.atomic64(offset)?.load(Ordering::Acquire))
    }

    /// Atomico `u32` alineado dentro de una region escribible.
    pub fn atomic_u32(&self, offset: usize) -> io::Result<&AtomicU32> {
        if self.access != SharedAccess::ReadWrite {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "region de solo lectura"));
        }
        self.atomic32(offset)
    }

    /// Atomico `u64` alineado dentro de una region escribible.
    pub fn atomic_u64(&self, offset: usize) -> io::Result<&AtomicU64> {
        if self.access != SharedAccess::ReadWrite {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "region de solo lectura"));
        }
        self.atomic64(offset)
    }

    fn atomic32(&self, offset: usize) -> io::Result<&AtomicU32> {
        self.range(offset, 4)?;
        if !offset.is_multiple_of(4) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "desplazamiento no alineado"));
        }
        // SAFETY: dentro de rango, alineado a 4 (la vista esta alineada a pagina) y vivo mientras
        // `self`. Los atomicos son la forma correcta de acceder a memoria modificada por otro.
        Ok(unsafe { AtomicU32::from_ptr(self.ptr.as_ptr().add(offset).cast()) })
    }

    fn atomic64(&self, offset: usize) -> io::Result<&AtomicU64> {
        self.range(offset, 8)?;
        if !offset.is_multiple_of(8) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "desplazamiento no alineado"));
        }
        // SAFETY: como en `atomic32`, con alineacion a 8.
        Ok(unsafe { AtomicU64::from_ptr(self.ptr.as_ptr().add(offset).cast()) })
    }
}

/// Copia `dst.len()` bytes desde `src` con lecturas volatiles: la memoria es de otro proceso y
/// puede cambiar durante la copia, y el compilador no debe suponer que no cambia (ni releer,
/// ni fusionar, ni deducir nada de lo leido). Palabras alineadas de 8 bytes y bytes en los bordes.
///
/// # Safety
/// `src..src + dst.len()` ha de ser legible durante toda la copia y no solapar `dst`.
unsafe fn copiar_desde(src: *const u8, dst: &mut [u8]) {
    let n = dst.len();
    let cabeza = src.align_offset(8).min(n);
    let mut i = 0;
    while i < cabeza {
        // SAFETY: `i < n`, dentro del rango legible.
        dst[i] = unsafe { src.add(i).read_volatile() };
        i += 1;
    }
    while i + 8 <= n {
        // SAFETY: `src + i` esta alineado a 8 (tras la cabeza) y los 8 bytes estan en el rango.
        let w = unsafe { src.add(i).cast::<u64>().read_volatile() };
        dst[i..i + 8].copy_from_slice(&w.to_ne_bytes());
        i += 8;
    }
    while i < n {
        // SAFETY: `i < n`, dentro del rango legible.
        dst[i] = unsafe { src.add(i).read_volatile() };
        i += 1;
    }
}

/// Como [`copiar_desde`], pero escribiendo `src` en `dst` con escrituras volatiles.
///
/// # Safety
/// `dst..dst + src.len()` ha de ser escribible durante toda la copia y no solapar `src`.
unsafe fn copiar_hacia(src: &[u8], dst: *mut u8) {
    let n = src.len();
    let cabeza = dst.align_offset(8).min(n);
    let mut i = 0;
    while i < cabeza {
        // SAFETY: `i < n`, dentro del rango escribible.
        unsafe { dst.add(i).write_volatile(src[i]) };
        i += 1;
    }
    while i + 8 <= n {
        let mut w = [0u8; 8];
        w.copy_from_slice(&src[i..i + 8]);
        // SAFETY: `dst + i` alineado a 8 y los 8 bytes dentro del rango.
        unsafe { dst.add(i).cast::<u64>().write_volatile(u64::from_ne_bytes(w)) };
        i += 8;
    }
    while i < n {
        // SAFETY: `i < n`, dentro del rango escribible.
        unsafe { dst.add(i).write_volatile(src[i]) };
        i += 1;
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        // SAFETY: `ptr` es la base de la vista mapeada por este valor, de `len` bytes; ningun
        // prestamo la sobrevive porque todos estan ligados a `&self`.
        unsafe { os::unmap(self.ptr, self.len) };
    }
}

impl std::fmt::Debug for SharedMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedMemory").field("len", &self.len).field("access", &self.access).finish()
    }
}

/// Archivo (o bytes) de solo lectura cuyo contenido no cambia mientras vive el valor, accesible sin
/// copiarlo.
///
/// Con [`FrozenMemory::open_file`] lo impide el sistema: en Windows el archivo se abre sin compartir
/// la escritura y el handle vive con el valor; en Linux se mapea tal cual solo si nadie sin ser el
/// administrador puede escribirlo, y si no, se copia a una region sellada contra la escritura.
///
/// Con [`FrozenMemory::from_broker`] quien lo garantiza es el proceso broker. Ninguna otra region
/// recibida puede ser `FrozenMemory`: quien la envia podria tener una vista escribible de la misma
/// seccion; se lee con [`SharedMemory::read`].
pub struct FrozenMemory {
    m: SharedMemory,
    /// En Windows, el handle que impide los cambios; `None`: lo tiene el broker.
    _file: Option<std::fs::File>,
}

impl FrozenMemory {
    pub fn len(&self) -> usize {
        self.m.len
    }

    pub fn is_empty(&self) -> bool {
        self.m.len == 0
    }

    /// Comparte la seccion con `peer` en solo lectura (alli se lee con copias).
    pub fn share_with(&self, peer: Peer<'_>) -> io::Result<SharedHandle> {
        self.m.share_with(peer, SharedAccess::ReadOnly)
    }
}

impl AsRef<[u8]> for FrozenMemory {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: vista legible de al menos `len` bytes que vive con `self`. Nadie la modifica:
        // aqui es de solo lectura y lo que hay debajo no puede cambiar mientras viva `self` (ver el
        // tipo y `from_broker`).
        unsafe { std::slice::from_raw_parts(self.m.ptr.as_ptr(), self.m.len) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_rw_and_bounds() {
        let m = SharedMemory::create(10_000).unwrap();
        m.write(9_990, &[1; 10]).unwrap();
        assert!(m.write(9_991, &[1; 10]).is_err());
        assert!(m.read(usize::MAX, &mut [0; 1]).is_err());
        let mut b = [0u8; 10];
        m.read(9_990, &mut b).unwrap();
        assert_eq!(b, [1; 10]);
        m.atomic_u32(0).unwrap().store(5, Ordering::Release);
        assert_eq!(m.load_u32(0).unwrap(), 5);
        assert!(m.atomic_u32(2).is_err());
        assert!(SharedMemory::create(0).is_err());
        assert!(SharedMemory::create(MAX_SHARED_BYTES + 1).is_err());
    }

    #[test]
    fn files_are_mapped_read_only() {
        let path = std::env::temp_dir().join(format!("sillar-mapa-{}", std::process::id()));
        std::fs::write(&path, b"contenido").unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let m = SharedMemory::from_file(&file).unwrap();
        let h = m.share_with(Peer::this_process(), SharedAccess::ReadOnly).unwrap();
        assert!(m.share_with(Peer::this_process(), SharedAccess::ReadWrite).is_err());
        let copy = SharedMemory::open_received(h, 9, SharedAccess::ReadOnly).unwrap();
        drop((m, file));
        let mut b = [0u8; 9];
        copy.read(0, &mut b).unwrap();
        assert_eq!(&b, b"contenido");
        drop(copy);
        std::fs::write(&path, b"").unwrap();
        assert!(SharedMemory::from_file(&std::fs::File::open(&path).unwrap()).is_err());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn copies_at_every_alignment() {
        let m = SharedMemory::create(64).unwrap();
        let src: Vec<u8> = (1..=64).collect();
        for off in 0..9 {
            for n in [0, 1, 7, 8, 9, 17, 64 - off] {
                m.write(0, &[0; 64]).unwrap();
                m.write(off, &src[..n]).unwrap();
                let mut b = vec![0u8; n];
                m.read(off, &mut b).unwrap();
                assert_eq!(b, &src[..n], "{off} {n}");
                let mut todo = [0u8; 64];
                m.read(0, &mut todo).unwrap();
                assert!(todo[..off].iter().chain(&todo[off + n..]).all(|&x| x == 0));
            }
        }
    }

    #[test]
    fn share_into_self_readonly() {
        // Compartir con el propio proceso ejercita el reparto con derechos minimos.
        let m = SharedMemory::create(4096).unwrap();
        m.write(0, b"abc").unwrap();
        let h = m.share_with(Peer::this_process(), SharedAccess::ReadOnly).unwrap();
        let ro = SharedMemory::open_received(h, 4096, SharedAccess::ReadOnly).unwrap();
        let mut b = [0u8; 3];
        ro.read(0, &mut b).unwrap();
        assert_eq!(&b, b"abc");
        assert!(ro.write(0, b"x").is_err());
        assert!(ro.atomic_u32(0).is_err());
        drop(ro);
        // Un handle de solo lectura no puede abrirse para escritura.
        let h2 = m.share_with(Peer::this_process(), SharedAccess::ReadOnly).unwrap();
        assert!(SharedMemory::open_received(h2, 4096, SharedAccess::ReadWrite).is_err());
        // Anunciar mas tamano del real falla.
        let h3 = m.share_with(Peer::this_process(), SharedAccess::ReadOnly).unwrap();
        assert!(SharedMemory::open_received(h3, 1 << 20, SharedAccess::ReadOnly).is_err());
    }
}
