//! Envoltorio de la memoria compartida con la interfaz de `sillar-media` (`SharedBytes`), para darsela al
//! motor. Es una copia del de `sillar_mediaproc::media::Shm`: asi el renderer no depende del crate del
//! proceso de medios (ni este de sillar-sys en `sillar-media`). Una prueba de `sillar`
//! (`shm_del_renderer_igual_que_el_de_medios`) comprueba que se comportan igual.

use sillar_media::shared::SharedBytes;
use sillar_sys::ipc::SharedMemory;

/// Memoria compartida entre procesos con la interfaz de `sillar-media`.
pub struct Shm(pub SharedMemory);

impl SharedBytes for Shm {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn read(&self, offset: usize, dst: &mut [u8]) -> bool {
        self.0.read(offset, dst).is_ok()
    }
    fn write(&self, offset: usize, src: &[u8]) -> bool {
        self.0.write(offset, src).is_ok()
    }
    fn load_u32(&self, offset: usize) -> u32 {
        self.0.load_u32(offset).unwrap_or(0)
    }
    fn load_u64(&self, offset: usize) -> u64 {
        self.0.load_u64(offset).unwrap_or(0)
    }
    fn store_u32(&self, offset: usize, v: u32) {
        if let Ok(a) = self.0.atomic_u32(offset) {
            a.store(v, std::sync::atomic::Ordering::Release);
        }
    }
    fn store_u64(&self, offset: usize, v: u64) {
        if let Ok(a) = self.0.atomic_u64(offset) {
            a.store(v, std::sync::atomic::Ordering::Release);
        }
    }
}
