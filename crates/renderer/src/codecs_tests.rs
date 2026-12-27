use super::*;
use sillar_sys::process::current_process;
use std::os::windows::io::AsHandle;

const AT: (PageId, DocumentId) = (4, 7);

/// Un `Memory` como el del navegador, con una manija de verdad.
fn memory(serial: u32, section: u32) -> CodecEvent {
    let len = 2 * codec_slot_len(64, 64);
    let shm = SharedMemory::create(len).unwrap();
    let handle = shm.share_with(current_process().as_handle(), SharedAccess::ReadOnly).unwrap().0;
    CodecEvent::Memory { memory: serial, section, handle, len: len as u64, slots: 2, width: 64, height: 64 }
}

/// Las secciones que se sueltan en `out`, y a quien se le habian dado.
fn released(out: &mut Vec<ToBrowser>) -> Vec<(PageId, DocumentId, u32, u32)> {
    let found = out
        .iter()
        .filter_map(|m| match m {
            ToBrowser::Codec { page, doc, decoder, op: CodecOp::Release { section } } => Some((*page, *doc, *decoder, *section)),
            _ => None,
        })
        .collect();
    out.clear();
    found
}

fn open(codecs: &mut Codecs, decoder: u32, out: &mut Vec<ToBrowser>) {
    codecs.send(AT, decoder, w::CodecOp::Open { width: 0, height: 0, config: Vec::new() }, out);
}

fn tell(codecs: &mut Codecs, decoder: u32, event: CodecEvent, out: &mut Vec<ToBrowser>) {
    codecs.event(AT, true, decoder, event, out);
}

fn frame(memory: u32) -> CodecEvent {
    let (width, height) = (64, 64);
    CodecEvent::Frame {
        generation: 0,
        number: 1,
        memory,
        slot: 0,
        width,
        height,
        crop_x: 0,
        crop_y: 0,
        visible_width: width,
        visible_height: height,
        matrix: 1,
        full_range: false,
    }
}

/// Cada memoria que se deja de mapear se dice una vez, sea por lo que sea.
#[test]
fn every_memory_let_go_is_told_once() {
    let (mut codecs, mut out) = (Codecs::default(), Vec::new());
    open(&mut codecs, 1, &mut out);
    tell(&mut codecs, 1, memory(1, 11), &mut out);
    tell(&mut codecs, 1, memory(2, 12), &mut out);
    // La anterior vale hasta el primer fotograma de la nueva.
    tell(&mut codecs, 1, frame(1), &mut out);
    assert_eq!(released(&mut out), []);
    tell(&mut codecs, 1, frame(2), &mut out);
    assert_eq!(released(&mut out), [(4, 7, 1, 11)]);
    tell(&mut codecs, 1, CodecEvent::Released {}, &mut out);
    assert_eq!(released(&mut out), [(4, 7, 1, 12)]);
    // Cerrar, volver a abrir y el fallo del navegador.
    tell(&mut codecs, 1, memory(3, 13), &mut out);
    codecs.send(AT, 1, w::CodecOp::Close, &mut out);
    assert_eq!(released(&mut out), [(4, 7, 1, 13)]);
    open(&mut codecs, 2, &mut out);
    tell(&mut codecs, 2, memory(1, 14), &mut out);
    open(&mut codecs, 2, &mut out);
    assert_eq!(released(&mut out), [(4, 7, 2, 14)]);
    tell(&mut codecs, 2, memory(1, 15), &mut out);
    tell(&mut codecs, 2, CodecEvent::Error { kind: 1 }, &mut out);
    assert_eq!(released(&mut out), [(4, 7, 2, 15)]);
    // El documento se va.
    open(&mut codecs, 3, &mut out);
    tell(&mut codecs, 3, memory(1, 16), &mut out);
    codecs.clear(&mut out);
    assert_eq!(released(&mut out), [(4, 7, 3, 16)]);
    codecs.clear(&mut out);
    assert_eq!(released(&mut out), []);
}

/// Y la que llega cuando ya no es de nadie: decodificador cerrado, documento anterior o pagina
/// cerrada.
#[test]
fn memory_for_nobody_is_told_at_once() {
    let (mut codecs, mut out) = (Codecs::default(), Vec::new());
    tell(&mut codecs, 9, memory(1, 21), &mut out);
    assert_eq!(released(&mut out), [(4, 7, 9, 21)]);
    codecs.event((4, 6), false, 9, memory(1, 22), &mut out);
    assert_eq!(released(&mut out), [(4, 6, 9, 22)]);
    out.extend(discard((5, 1), 2, memory(1, 23)));
    assert_eq!(released(&mut out), [(5, 1, 2, 23)]);
    assert!(discard(AT, 2, CodecEvent::Released {}).is_none());
}
