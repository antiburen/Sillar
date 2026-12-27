//! El paso de los `VideoDecoder` de una pagina entre el motor y el navegador: parte los trozos, y
//! lee los fotogramas de la memoria que el navegador comparte (solo lectura). Cada memoria que
//! deja de mapear, o que llega cuando ya no es de nadie, se le dice al navegador (`Release`): sin
//! eso no la puede volver a dar.

use sillar_protocol::codecs::{CodecEvent, CodecOp, MAX_CODEC_PART};
use sillar_protocol::media::codec_slot_len;
use sillar_protocol::{Bytes, DocumentId, PageId, ToBrowser};
use sillar_sys::ipc::{SharedAccess, SharedHandle, SharedMemory};
use sillar_webapi::codecs as w;
use std::collections::HashMap;

/// A quien se dio una memoria: pagina, documento y decodificador.
type Owner = (PageId, DocumentId, u32);

/// Una memoria de huecos.
struct Memory {
    owner: Owner,
    /// La entrega, como la nombra el navegador.
    section: u32,
    serial: u32,
    shm: SharedMemory,
    slots: u32,
    width: u32,
    height: u32,
}

/// Las memorias de fotogramas de cada decodificador abierto del documento, la ultima al final.
#[derive(Default)]
pub(crate) struct Codecs(HashMap<u32, Vec<Memory>>);

/// El aviso de que la entrega `section`, hecha a `owner`, ya no se mapea.
fn release((page, doc, decoder): Owner, section: u32) -> ToBrowser {
    ToBrowser::Codec { page, doc, decoder, op: CodecOp::Release { section } }
}

/// Desmapea `memories` y lo dice.
fn give_back(memories: impl IntoIterator<Item = Memory>, out: &mut Vec<ToBrowser>) {
    for m in memories {
        let (owner, section) = (m.owner, m.section);
        drop(m);
        out.push(release(owner, section));
    }
}

impl Codecs {
    /// Manda al navegador lo que el motor hace con `decoder`.
    pub(crate) fn send(&mut self, (page, doc): (PageId, DocumentId), decoder: u32, op: w::CodecOp, out: &mut Vec<ToBrowser>) {
        match op {
            w::CodecOp::Open { .. } => give_back(self.0.insert(decoder, Vec::new()).unwrap_or_default(), out),
            w::CodecOp::Close => give_back(self.0.remove(&decoder).unwrap_or_default(), out),
            _ => {}
        }
        let mut push = |op| out.push(ToBrowser::Codec { page, doc, decoder, op });
        match op {
            w::CodecOp::Open { width, height, config } => push(CodecOp::Open { width, height, config: Bytes(config) }),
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
            w::CodecOp::Close => push(CodecOp::Close {}),
        }
    }

    /// Lo que el navegador dice de `decoder`, del documento `at`: lo que el motor tiene que saber.
    /// `current`: es del documento que hay.
    pub(crate) fn event(
        &mut self,
        at: (PageId, DocumentId),
        current: bool,
        decoder: u32,
        event: CodecEvent,
        out: &mut Vec<ToBrowser>,
    ) -> Option<w::CodecEvent> {
        if !current {
            out.extend(discard(at, decoder, event));
            return None;
        }
        match event {
            CodecEvent::Memory { memory, section, handle, len, slots, width, height } => {
                let owner = (at.0, at.1, decoder);
                // Se abre aunque el decodificador ya no este: asi se cierra.
                let shm = usize::try_from(len).ok().and_then(|len| SharedMemory::open_received(SharedHandle(handle), len, SharedAccess::ReadOnly).ok());
                match (shm, self.0.get_mut(&decoder)) {
                    (Some(shm), Some(memories)) => memories.push(Memory { owner, section, serial: memory, shm, slots, width, height }),
                    (shm, _) => {
                        drop(shm);
                        out.push(release(owner, section));
                    }
                }
                None
            }
            CodecEvent::Frame { generation, number, memory, slot, width, height, crop_x, crop_y, visible_width, visible_height, matrix, full_range } => {
                let memories = self.0.get_mut(&decoder)?;
                // Ya escribe en esta: las anteriores no se leeran mas.
                give_back(memories.extract_if(.., |m| m.serial < memory), out);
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
                give_back(self.0.remove(&decoder).unwrap_or_default(), out);
                Some(w::CodecEvent::Failed(match kind {
                    1 => w::CodecFail::Data,
                    2 => w::CodecFail::Unsupported,
                    _ => w::CodecFail::Resources,
                }))
            }
            CodecEvent::Released {} => {
                if let Some(memories) = self.0.get_mut(&decoder) {
                    give_back(std::mem::take(memories), out);
                }
                None
            }
        }
    }

    /// El documento se va: se suelta todo.
    pub(crate) fn clear(&mut self, out: &mut Vec<ToBrowser>) {
        give_back(self.0.drain().flat_map(|(_, memories)| memories), out);
    }
}

/// Un aviso que ya no es de nadie: la manija que trajera se cierra, y lo que hay que contestar.
pub(crate) fn discard((page, doc): (PageId, DocumentId), decoder: u32, event: CodecEvent) -> Option<ToBrowser> {
    let CodecEvent::Memory { section, handle, len, .. } = event else { return None };
    if let Ok(len) = usize::try_from(len) {
        drop(SharedMemory::open_received(SharedHandle(handle), len, SharedAccess::ReadOnly));
    }
    Some(release((page, doc, decoder), section))
}

#[cfg(test)]
#[path = "codecs_tests.rs"]
mod tests;
