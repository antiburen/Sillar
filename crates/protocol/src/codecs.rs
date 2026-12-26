//! `VideoDecoder` de una pagina: lo que su documento pide (`CodecOp`) y lo que el navegador le
//! contesta (`CodecEvent`). El navegador no mira dentro de los trozos: lleva las cuentas, crea la
//! memoria de los fotogramas y lo reenvia al proceso de medios (ver `media`). Los dos sentidos se
//! validan como hostiles.
//!
//! El numero de decodificador lo pone el renderer y solo vale dentro de su documento: abrir otra
//! vez el mismo cierra el anterior. Lo que se diga de uno que ya no existe se ignora.

use crate::media::{MAX_CODEC_CHUNK, MAX_CODEC_CONFIG, MAX_CODEC_PIXELS, MAX_CODEC_SLOTS, MIN_CODEC_SLOTS, codec_slot_len};
use crate::types::MAX_VIDEO_SIDE;
use crate::wire::Bytes;
use crate::wire_enum;

/// Parte de un trozo comprimido en un mensaje.
pub const MAX_CODEC_PART: usize = 256 << 10;
/// Trozos de un decodificador que pueden estar sin admitir (`Taken`) a la vez, y sus bytes. Uno
/// solo cabe siempre.
pub const MAX_CODEC_IN_FLIGHT: usize = 8;
pub const MAX_CODEC_IN_FLIGHT_BYTES: usize = MAX_CODEC_CHUNK;
/// `Flush` sin contestar de un decodificador.
pub const MAX_CODEC_FLUSHES: u32 = 32;
/// Decodificadores abiertos de un documento y de una pestana.
pub const MAX_DOCUMENT_CODECS: usize = 16;
pub const MAX_TAB_CODECS: usize = 32;

wire_enum! {
    /// Del renderer al navegador.
    pub enum CodecOp {
        /// Abre un decodificador H.264. `width` y `height`: el tamano codificado que dice la
        /// pagina (0: no lo dice). `config`: `avcC`; vacio, los trozos son Annex B.
        Open = 1 { width: u32, height: u32, config: Bytes },
        /// Parte del trozo `number`, de `total` bytes. Las partes de un trozo van seguidas y los
        /// numeros crecen.
        Chunk = 2 { number: u32, offset: u32, total: u32, key: bool, data: Bytes },
        /// Ya se copio el fotograma del hueco.
        Free = 3 { memory: u32, slot: u32 },
        Flush = 4 {},
        /// Tira lo pendiente; lo que salga despues lleva `generation`.
        Reset = 5 { generation: u32 },
        Close = 6 {},
        /// Ya no mapea la seccion de la entrega `section` (la de su `Memory`): el navegador puede
        /// volver a darla. La manda quien la recibio, aunque su pagina o su decodificador ya no
        /// esten.
        Release = 7 { section: u32 },
    }
}

wire_enum! {
    /// Del navegador al renderer.
    pub enum CodecEvent {
        /// Memoria de solo lectura con `slots` huecos (ver `media::codec_slot_len`). `memory` la
        /// numera; la anterior vale hasta el primer fotograma de esta. `section`: lo que se dice en
        /// `Release` al dejar de mapearla.
        Memory = 1 { memory: u32, section: u32, handle: u64, len: u64, slots: u32, width: u32, height: u32 },
        /// Fotograma del trozo `number` en un hueco: `width`x`height` codificados en NV12 y la
        /// zona visible. `matrix`: 0 BT.601, 1 BT.709, 2 BT.2020.
        Frame = 2 { generation: u32, number: u32, memory: u32, slot: u32, width: u32, height: u32, crop_x: u32, crop_y: u32, visible_width: u32, visible_height: u32, matrix: u8, full_range: bool },
        /// El trozo `number` entro en el decodificador: cabe otro.
        Taken = 3 { generation: u32, number: u32 },
        Flushed = 4 { generation: u32 },
        /// El decodificador no sigue. `kind`: 1 datos que no se entienden, 2 configuracion no
        /// admitida, 3 sin recursos.
        Error = 5 { kind: u8 },
        /// Ya no usa su memoria de huecos.
        Released = 6 {},
    }
}

fn coded(width: u32, height: u32) -> bool {
    let side = |v: u32| (1..=MAX_VIDEO_SIDE).contains(&v);
    side(width) && side(height) && u64::from(width) * u64::from(height) <= MAX_CODEC_PIXELS
}

impl CodecOp {
    pub fn is_valid(&self) -> bool {
        match self {
            CodecOp::Open { width, height, config } => ((*width, *height) == (0, 0) || coded(*width, *height)) && config.0.len() <= MAX_CODEC_CONFIG,
            CodecOp::Chunk { offset, total, data, .. } => {
                data.0.len() <= MAX_CODEC_PART && *total as usize <= MAX_CODEC_CHUNK && u64::from(*offset) + data.0.len() as u64 <= u64::from(*total)
            }
            CodecOp::Free { slot, .. } => *slot < MAX_CODEC_SLOTS,
            CodecOp::Flush {} | CodecOp::Reset { .. } | CodecOp::Close {} | CodecOp::Release { .. } => true,
        }
    }
}

impl CodecEvent {
    pub fn is_valid(&self) -> bool {
        match *self {
            CodecEvent::Memory { len, slots, width, height, .. } => {
                (MIN_CODEC_SLOTS..=MAX_CODEC_SLOTS).contains(&slots) && coded(width, height) && len == u64::from(slots) * codec_slot_len(width, height) as u64
            }
            CodecEvent::Frame { slot, width, height, crop_x, crop_y, visible_width, visible_height, matrix, .. } => {
                slot < MAX_CODEC_SLOTS
                    && coded(width, height)
                    && width % 2 == 0
                    && height % 2 == 0
                    && visible_width > 0
                    && visible_height > 0
                    && crop_x.checked_add(visible_width).is_some_and(|r| r <= width)
                    && crop_y.checked_add(visible_height).is_some_and(|b| b <= height)
                    && matrix <= 2
            }
            CodecEvent::Error { kind } => (1..=3).contains(&kind),
            CodecEvent::Taken { .. } | CodecEvent::Flushed { .. } | CodecEvent::Released {} => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ToBrowser, ToRenderer};

    fn op(op: CodecOp) -> ToBrowser {
        ToBrowser::Codec { page: 1, doc: 2, decoder: 3, op }
    }

    fn event(event: CodecEvent) -> ToRenderer {
        ToRenderer::Codec { page: 1, doc: 2, decoder: 3, event }
    }

    fn chunk(offset: u32, total: u32, len: usize) -> CodecOp {
        CodecOp::Chunk { number: 1, offset, total, key: true, data: Bytes(vec![0; len]) }
    }

    fn frame(width: u32, height: u32, crop_x: u32, visible_width: u32, slot: u32, matrix: u8) -> CodecEvent {
        CodecEvent::Frame {
            generation: 0,
            number: 1,
            memory: 1,
            slot,
            width,
            height,
            crop_x,
            crop_y: 0,
            visible_width,
            visible_height: height,
            matrix,
            full_range: false,
        }
    }

    fn memory(slots: u32, width: u32, height: u32) -> CodecEvent {
        CodecEvent::Memory { memory: 1, section: 9, handle: 4, len: u64::from(slots) * codec_slot_len(width, height) as u64, slots, width, height }
    }

    #[test]
    fn decoder_messages_are_bounded() {
        let good = [
            op(CodecOp::Open { width: 0, height: 0, config: Bytes(vec![1; MAX_CODEC_CONFIG]) }),
            op(CodecOp::Open { width: 320, height: 240, config: Bytes(Vec::new()) }),
            op(chunk(0, MAX_CODEC_PART as u32 + 1, MAX_CODEC_PART)),
            op(chunk(0, 0, 0)),
            op(CodecOp::Free { memory: 1, slot: MAX_CODEC_SLOTS - 1 }),
            op(CodecOp::Flush {}),
            op(CodecOp::Reset { generation: 7 }),
            op(CodecOp::Close {}),
            op(CodecOp::Release { section: u32::MAX }),
        ];
        for m in &good {
            assert_eq!(ToBrowser::decode(&m.encode()).as_ref(), Ok(m));
        }
        let bad = [
            op(CodecOp::Open { width: 320, height: 0, config: Bytes(Vec::new()) }),
            op(CodecOp::Open { width: 8192, height: 8192, config: Bytes(Vec::new()) }),
            op(CodecOp::Open { width: 0, height: 0, config: Bytes(vec![1; MAX_CODEC_CONFIG + 1]) }),
            op(chunk(0, MAX_CODEC_CHUNK as u32 + 1, 1)),
            op(chunk(0, 8, MAX_CODEC_PART + 1)),
            op(chunk(u32::MAX, 8, 1)),
            op(CodecOp::Free { memory: 1, slot: MAX_CODEC_SLOTS }),
        ];
        for m in &bad {
            assert!(ToBrowser::decode(&m.encode()).is_err(), "{m:?}");
        }
        let good = [
            event(memory(MIN_CODEC_SLOTS, 1920, 1088)),
            event(frame(1920, 1088, 4, 1916, 0, 2)),
            event(CodecEvent::Taken { generation: 1, number: 2 }),
            event(CodecEvent::Flushed { generation: 1 }),
            event(CodecEvent::Error { kind: 3 }),
            event(CodecEvent::Released {}),
        ];
        for m in &good {
            assert_eq!(ToRenderer::decode(&m.encode()).as_ref(), Ok(m));
        }
        let mut short = memory(2, 320, 240);
        if let CodecEvent::Memory { len, .. } = &mut short {
            *len -= 1;
        }
        let bad = [
            event(short),
            event(memory(MAX_CODEC_SLOTS + 1, 320, 240)),
            event(memory(2, 8192, 8192)),
            // Impar, recorte que se sale, hueco y matriz que no hay.
            event(frame(321, 240, 0, 320, 0, 1)),
            event(frame(320, 240, 1, 320, 0, 1)),
            event(frame(320, 240, u32::MAX, 320, 0, 1)),
            event(frame(320, 240, 0, 320, MAX_CODEC_SLOTS, 1)),
            event(frame(320, 240, 0, 320, 0, 3)),
            event(CodecEvent::Error { kind: 0 }),
        ];
        for m in &bad {
            assert!(ToRenderer::decode(&m.encode()).is_err(), "{m:?}");
        }
    }

    /// Bytes cambiados de mensajes buenos: se rechazan o cumplen los topes, sin fallar.
    #[test]
    fn mangled_decoder_messages_never_pass_the_limits() {
        let base = [
            op(CodecOp::Open { width: 320, height: 240, config: Bytes(vec![1, 2, 3, 4]) }).encode(),
            op(chunk(0, 3, 3)).encode(),
            event(memory(2, 320, 240)).encode(),
            event(frame(320, 240, 0, 320, 1, 1)).encode(),
        ];
        let mut seed = 0x9e37_79b9_u32;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize % n
        };
        for i in 0..40_000 {
            let mut b = base[i % base.len()].clone();
            for _ in 0..1 + next(4) {
                let at = next(b.len());
                b[at] = next(256) as u8;
            }
            if let Ok(ToBrowser::Codec { op, .. }) = ToBrowser::decode(&b) {
                assert!(op.is_valid());
            }
            if let Ok(ToRenderer::Codec { event: CodecEvent::Memory { len, .. }, .. }) = ToRenderer::decode(&b) {
                assert!(len <= u64::from(MAX_CODEC_SLOTS) * codec_slot_len(8192, 4096) as u64);
            }
        }
    }
}
