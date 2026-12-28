//! Envoltorio de la memoria compartida con la interfaz de `sillar-media` (`SharedBytes`), para darsela al
//! motor. Es una copia del de `sillar_mediaproc::media::Shm`: asi el renderer no depende del crate del
//! proceso de medios (ni este de sillar-sys en `sillar-media`). Una prueba de `sillar`
//! (`shm_del_renderer_igual_que_el_de_medios`) comprueba que se comportan igual.

use sillar_engine::host::MseBytes;
use sillar_media::shared::SharedBytes;
use sillar_protocol as p;
use sillar_sys::ipc::{Peer, SharedAccess, SharedMemory};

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

/// Los mensajes con los bytes de una tanda de muestras de `MediaSource`. Si no caben en uno, van en
/// memoria compartida que el navegador recoge, sin pasar por la tuberia ni parar este hilo; si no
/// (o si no se puede), en trozos.
pub(crate) fn mse_data(track: u32, data: &MseBytes) -> Vec<p::MseOp> {
    if let Some(section) = leave_for_browser(data) {
        return vec![p::MseOp::Shared { track, section, len: data.len() as u32 }];
    }
    let mut ops = Vec::new();
    let mut chunk = Vec::new();
    for mut part in data.parts() {
        while !part.is_empty() {
            let (now, later) = part.split_at(part.len().min(p::MAX_MSE_DATA - chunk.len()));
            chunk.extend_from_slice(now);
            part = later;
            if chunk.len() == p::MAX_MSE_DATA {
                ops.push(p::MseOp::Data { track, data: p::Bytes(std::mem::take(&mut chunk)) });
            }
        }
    }
    if !chunk.is_empty() {
        ops.push(p::MseOp::Data { track, data: p::Bytes(chunk) });
    }
    ops
}

/// Una seccion con `data` para que la recoja el navegador; el valor de su handle aqui.
fn leave_for_browser(data: &MseBytes) -> Option<u64> {
    if !SharedMemory::CAN_BE_TAKEN || data.len() <= p::MAX_MSE_DATA || data.len() > p::MAX_MSE_SHARED {
        return None;
    }
    let memory = SharedMemory::create(data.len()).ok()?;
    let mut at = 0;
    for part in data.parts() {
        memory.write(at, part).ok()?;
        at += part.len();
    }
    // La copia que queda abierta es la que el navegador recoge y cierra.
    Some(memory.share_with(Peer::this_process(), SharedAccess::ReadOnly).ok()?.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_sys::ipc::SharedHandle;
    use std::sync::Arc;

    /// Lo grande no va en trozos por la tuberia: una sola orden con una seccion que lo tiene, en
    /// orden aunque venga de varios segmentos. Lo pequeno, en un mensaje.
    #[test]
    fn large_batches_leave_in_shared_memory() {
        let segment: Arc<Vec<u8>> = Arc::new((0..900_000u32).map(|i| (i % 251) as u8).collect());
        let mut data = MseBytes::default();
        data.push(&segment, 3..300_000);
        data.push(&segment, 500_000..900_000);
        let all: Vec<u8> = data.parts().flatten().copied().collect();
        let ops = mse_data(7, &data);
        if SharedMemory::CAN_BE_TAKEN {
            let [p::MseOp::Shared { track: 7, section, len }] = ops[..] else { panic!("{} ordenes", ops.len()) };
            assert_eq!(len as usize, all.len());
            let memory = SharedMemory::open_received(SharedHandle(section), all.len(), SharedAccess::ReadOnly).unwrap();
            let mut got = vec![0; all.len()];
            memory.read(0, &mut got).unwrap();
            assert!(got == all);
        } else {
            assert!(ops.len() == 3 && ops.iter().all(|o| matches!(o, p::MseOp::Data { track: 7, .. })));
        }
        let mut small = MseBytes::default();
        small.push(&segment, 0..100);
        small.push(&segment, 200..300);
        let want = [&segment[..100], &segment[200..300]].concat();
        assert_eq!(mse_data(1, &small), [p::MseOp::Data { track: 1, data: p::Bytes(want) }]);
    }
}
