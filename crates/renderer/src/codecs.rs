//! El paso de los `VideoDecoder` de una pagina entre el motor y el navegador: parte los trozos, y
//! lee los fotogramas de la memoria que el navegador comparte (solo lectura).

use rsm_protocol::codecs::{CodecEvent, CodecOp, MAX_CODEC_PART};
use rsm_protocol::media::codec_slot_len;
use rsm_protocol::{Bytes, DocumentId, PageId, ToBrowser};
use rsm_sys::ipc::{SharedAccess, SharedHandle, SharedMemory};
use rsm_webapi::codecs as w;
use std::collections::HashMap;

/// Una memoria de huecos.
struct Memory {
    serial: u32,
    shm: SharedMemory,
    slots: u32,
    width: u32,
    height: u32,
}

/// Las memorias de fotogramas de cada decodificador abierto del documento, la ultima al final.
#[derive(Default)]
pub(crate) struct Codecs(HashMap<u32, Vec<Memory>>);

impl Codecs {
    /// Manda al navegador lo que el motor hace con `decoder`.
    pub(crate) fn send(&mut self, (page, doc): (PageId, DocumentId), decoder: u32, op: w::CodecOp, out: &mut Vec<ToBrowser>) {
        let mut push = |op| out.push(ToBrowser::Codec { page, doc, decoder, op });
        match op {
            w::CodecOp::Open { width, height, config } => {
                self.0.insert(decoder, Vec::new());
                push(CodecOp::Open { width, height, config: Bytes(config) });
            }
            w::CodecOp::Chunk { number, key, data } => {
                let total = data.len() as u32;
                let mut offset = 0;
                for part in data.chunks(MAX_CODEC_PART) {
                    push(CodecOp::Chunk { number, offset, total, key, data: Bytes(part.to_vec()) });
                    offset += part.len() as u32;
                }
                if data.is_empty() {
                    push(CodecOp::Chunk { number, offset: 0, total: 0, key, data: Bytes(Vec::new()) });
                }
            }
            w::CodecOp::Free { memory, slot } => push(CodecOp::Free { memory, slot }),
            w::CodecOp::Flush => push(CodecOp::Flush {}),
            w::CodecOp::Reset { generation } => push(CodecOp::Reset { generation }),
            w::CodecOp::Close => {
                self.0.remove(&decoder);
                push(CodecOp::Close {});
            }
        }
    }

    /// Lo que el navegador dice de `decoder`: lo que el motor tiene que saber. `current`: es del
    /// documento que hay.
    pub(crate) fn event(&mut self, current: bool, decoder: u32, event: CodecEvent) -> Option<w::CodecEvent> {
        if !current {
            discard(event);
            return None;
        }
        match event {
            CodecEvent::Memory { memory, handle, len, slots, width, height } => {
                // Se abre aunque el decodificador ya no este: asi se cierra.
                let shm = usize::try_from(len).ok().and_then(|len| SharedMemory::open_received(SharedHandle(handle), len, SharedAccess::ReadOnly).ok())?;
                self.0.get_mut(&decoder)?.push(Memory { serial: memory, shm, slots, width, height });
                None
            }
            CodecEvent::Frame { generation, number, memory, slot, width, height, crop_x, crop_y, visible_width, visible_height, matrix, full_range } => {
                let memories = self.0.get_mut(&decoder)?;
                // Ya escribe en esta: las anteriores no se leeran mas.
                memories.retain(|m| m.serial >= memory);
                let m = memories.iter().find(|m| m.serial == memory)?;
                if slot >= m.slots || width > m.width || height > m.height {
                    return None;
                }
                let mut data = vec![0; width as usize * height as usize * 3 / 2];
                m.shm.read(slot as usize * codec_slot_len(m.width, m.height), &mut data).ok()?;
                let visible = (crop_x, crop_y, visible_width, visible_height);
                Some(w::CodecEvent::Picture(w::Picture { generation, number, memory, slot, width, height, visible, matrix, full_range, data }))
            }
            CodecEvent::Taken { generation, number } => Some(w::CodecEvent::Taken { generation, number }),
            CodecEvent::Flushed { generation } => Some(w::CodecEvent::Flushed { generation }),
            CodecEvent::Error { kind } => {
                self.0.remove(&decoder);
                Some(w::CodecEvent::Failed(match kind {
                    1 => w::CodecFail::Data,
                    2 => w::CodecFail::Unsupported,
                    _ => w::CodecFail::Resources,
                }))
            }
            CodecEvent::Released {} => {
                if let Some(memories) = self.0.get_mut(&decoder) {
                    memories.clear();
                }
                None
            }
        }
    }
}

/// Un aviso que ya no es de nadie: la manija que trajera se cierra.
pub(crate) fn discard(event: CodecEvent) {
    if let CodecEvent::Memory { handle, len, .. } = event
        && let Ok(len) = usize::try_from(len)
    {
        drop(SharedMemory::open_received(SharedHandle(handle), len, SharedAccess::ReadOnly));
    }
}
