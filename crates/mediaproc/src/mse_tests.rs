//! Pruebas de lo guardado de un `MediaSource` (`media/mse.rs`).

use super::*;

/// Muestra H.264 de un solo corte con prefijo de 4 bytes.
fn slice(ref_idc: u8, kind: u8) -> Box<[u8]> {
    [0, 0, 0, 4, (ref_idc << 5) | kind, 0x88, 0x84, 0x21].into()
}

/// Lo que entrega `Store::read` tras resolver un salto a `at` desde la primera muestra.
fn piece(data: Box<[u8]>) -> Piece {
    Piece { len: data.len() as u32, at: 0, chunk: Arc::new(data.into_vec()) }
}

fn deliver(frames: &[(i64, i64, u8, u8)], at: Option<i64>) -> Vec<i64> {
    let cfg =
        MseTrack { id: 1, video: true, codec: sillar_protocol::MSE_CODEC_H264, a: 16, b: 16, config: sillar_protocol::Bytes(Vec::new()), par_h: 1, par_v: 1 };
    let frames =
        frames.iter().map(|&(pts, dts, r, k)| Stored { pts, dts, duration: 1, key: k == 5, discard: 0, config: 0, data: piece(slice(r, k)) }).collect();
    let configs = vec![Config { serial: 0, cfg, avc: Some((4, Vec::new())) }];
    let mut t = Track {
        id: 1,
        video: true,
        configs,
        current: 0,
        given: 0,
        frames,
        next: 0,
        pending: Vec::new(),
        seek: None,
        skip: at.map(|a| (a, 0)),
        end_sent: false,
        reach: Reach::Any,
        longest: 1,
    };
    let mut out = Vec::new();
    loop {
        skip_disposable(&mut t);
        let Some(f) = t.frames.get(t.next) else { return out };
        out.push(f.pts);
        t.next += 1;
        if let Some((_, n)) = &mut t.skip {
            *n += 1;
        }
    }
}

#[test]
fn the_picture_behind_the_screen_resumes_from_its_last_key_frame() {
    let store = Store::default();
    store.apply(MseOp::Tracks { tracks: vec![quality(1, 16)] }).unwrap();
    for key in [0, 3, 6] {
        append(&store, key..key + 3, key);
    }
    let next = || lock(&store.st).tracks[0].next;
    // Lo siguiente aun no se ha visto: nada que saltar.
    assert!(!store.catch_up(1, 0));
    assert_eq!(next(), 0);
    // Visto hasta 7: se sigue desde el clave 6, sin decodificar lo anterior.
    assert!(store.catch_up(1, 7));
    assert_eq!(next(), 6);
    assert!(!store.catch_up(1, 6), "lo siguiente acaba despues de lo visto");
    assert!(!store.catch_up(2, 7), "pista inexistente");
    // Con un salto pendiente manda el salto.
    lock(&store.st).tracks[0].next = 0;
    store.seek(100);
    assert!(!store.catch_up(1, 7));
}

#[test]
fn seek_skips_only_disposable_samples_before_the_target() {
    // Orden de decodificacion: I0 P3 b1 b2 P6 b4 b5 B7(referencia) b8. Se pasan los b
    // anteriores a 5; el que se muestra en 5, las referencias y lo posterior, no.
    let gop = [(0, 0, 3, 5), (3, 1, 2, 1), (1, 2, 0, 1), (2, 3, 0, 1), (6, 4, 2, 1), (4, 5, 0, 1), (5, 6, 0, 1), (7, 7, 1, 1), (8, 8, 0, 1)];
    assert_eq!(deliver(&gop, Some(5)), [0, 3, 6, 5, 7, 8]);
    assert_eq!(deliver(&gop, None), [0, 3, 1, 2, 6, 4, 5, 7, 8], "sin salto, todo");
    assert_eq!(deliver(&[(1, 0, 0, 1), (2, 1, 0, 1), (5, 2, 2, 1)], Some(4)), [1, 5], "la primera tras el salto, siempre");
    assert!(!disposable_h264(&slice(1, 1), 4) && !disposable_h264(&slice(0, 5), 4) && !disposable_h264(&slice(0, 6), 4), "referencia, IDR o sin cortes");
    assert!(!disposable_h264(&[0, 0, 0, 9, 1], 4) && !disposable_h264(&[], 4) && !disposable_h264(&slice(0, 1), 3), "lo que no se entiende se entrega");
    assert!(disposable_h264(&[0, 2, 0x01, 0x88], 2), "prefijo de 2 bytes");
    let two = [slice(0, 1).to_vec(), slice(2, 1).to_vec()].concat();
    assert!(!disposable_h264(&two, 4), "dos cortes, uno de referencia");
}

/// avcC con un SPS y un PPS que llevan `tag` (para reconocerlos en lo que se entrega).
fn quality(tag: u8, width: u32) -> MseTrack {
    let avcc = vec![1, 0x42, 0, 0x1e, 0xff, 0xe1, 0, 2, 0x67, tag, 1, 0, 2, 0x68, tag];
    MseTrack { id: 1, video: true, codec: sillar_protocol::MSE_CODEC_H264, a: width, b: width / 2, config: sillar_protocol::Bytes(avcc), par_h: 1, par_v: 1 }
}

/// Anade muestras de un corte (IDR en `key`) en orden.
fn append(store: &Store, pts: std::ops::Range<i64>, key: i64) {
    let mut data = Vec::new();
    let mut frames = Vec::new();
    for p in pts {
        let nal = if p == key { [0, 0, 0, 2, 0x65, 0x88] } else { [0, 0, 0, 2, 0x41, 0x9a] };
        data.extend_from_slice(&nal);
        frames.push(MseFrame { pts: p, dts: p, duration: 1, size: 6, key: p == key, discard: 0 });
    }
    store.apply(MseOp::Data { track: 1, data: sillar_protocol::Bytes(data) }).unwrap();
    store.apply(MseOp::Frames { track: 1, frames }).unwrap();
}

/// Lo que se entrega hasta agotar lo guardado: `pts` (con `k` y la marca del SPS si es un
/// fotograma clave) o `cambio <ancho>` con el ancho de la configuracion nueva.
fn delivered(store: &Store) -> Vec<String> {
    let mut g = lock(&store.st);
    let t = g.tracks.iter_mut().find(|t| t.id == 1).unwrap();
    let mut out = Vec::new();
    while let Some(d) = next(t, false).unwrap() {
        out.push(match d {
            Demuxed::FormatChanged(_) => format!("cambio {}", t.given().unwrap().cfg.a),
            Demuxed::Packet(p) => {
                let data = p.to_vec().unwrap();
                if p.keyframe { format!("{}k{}", p.time, data[5]) } else { p.time.to_string() }
            }
            _ => "?".into(),
        });
    }
    out
}

/// Un envio de bytes para muchas muestras, en varios mensajes de muestras: cada una se lleva
/// los suyos, en orden, y no queda nada.
#[test]
fn frames_take_their_bytes_in_order() {
    let store = Store::default();
    store.apply(MseOp::Tracks { tracks: vec![quality(1, 320)] }).unwrap();
    store.apply(MseOp::Data { track: 1, data: sillar_protocol::Bytes((0..10).collect()) }).unwrap();
    let frame = |p: i64, size: u32| MseFrame { pts: p, dts: p, duration: 1, size, key: p == 0, discard: 0 };
    store.apply(MseOp::Frames { track: 1, frames: vec![frame(0, 3), frame(1, 1)] }).unwrap();
    assert_eq!(lock(&store.st).tracks[0].pending, [4, 5, 6, 7, 8, 9]);
    store.apply(MseOp::Frames { track: 1, frames: vec![frame(2, 2), frame(3, 4)] }).unwrap();
    {
        let g = lock(&store.st);
        let t = &g.tracks[0];
        let data: Vec<&[u8]> = t.frames.iter().map(|f| &f.data[..]).collect();
        assert_eq!(data, [&[0, 1, 2][..], &[3], &[4, 5], &[6, 7, 8, 9]]);
        assert!(t.pending.is_empty());
        assert_eq!(g.bytes, 10);
    }
    assert_eq!(store.apply(MseOp::Frames { track: 1, frames: vec![frame(4, 1)] }), Err("muestra sin datos"));
}

/// Las muestras son trozos de lo que llego, sin copiarlo, y quitar parte suelta esa memoria.
#[test]
fn samples_are_pieces_of_what_arrived_and_removing_frees_it() {
    let store = Store::default();
    store.apply(MseOp::Tracks { tracks: vec![quality(1, 320)] }).unwrap();
    let data: Vec<u8> = (0..100_000).map(|i| (i % 251) as u8).collect();
    let (all, at) = (data.clone(), data.as_ptr());
    store.apply(MseOp::Data { track: 1, data: sillar_protocol::Bytes(data) }).unwrap();
    let frames = |r: std::ops::Range<i64>| r.map(|p| MseFrame { pts: p, dts: p, duration: 1, size: 1000, key: p % 5 == 0, discard: 0 }).collect();
    store.apply(MseOp::Frames { track: 1, frames: frames(0..100) }).unwrap();
    let chunk = {
        let g = lock(&store.st);
        let t = &g.tracks[0];
        assert!(t.frames.iter().all(|f| Arc::ptr_eq(&f.data.chunk, &t.frames[0].data.chunk)));
        assert_eq!(t.frames[0].data.as_ptr(), at, "copiado");
        assert_eq!(t.pending.capacity(), 0);
        Arc::downgrade(&t.frames[0].data.chunk)
    };
    let held = |store: &Store| {
        let g = lock(&store.st);
        let mut chunks: Vec<(*const u8, usize)> = g.tracks[0].frames.iter().map(|f| (f.data.chunk.as_ptr(), f.data.chunk.len())).collect();
        chunks.dedup();
        chunks
    };
    // Poco: el trozo se queda. Con mas de 1/8 sin usar, lo que queda pasa a otro y este se suelta.
    store.apply(MseOp::Remove { track: 1, start: 0, end: 5 }).unwrap();
    assert_eq!(held(&store), [(at, 100_000)]);
    store.apply(MseOp::Remove { track: 1, start: 5, end: 50 }).unwrap();
    assert_eq!(held(&store).iter().map(|c| c.1).collect::<Vec<_>>(), [50_000]);
    assert!(chunk.upgrade().is_none(), "el trozo viejo sigue vivo");
    let g = lock(&store.st);
    assert_eq!(g.bytes, 50_000);
    let left: Vec<u8> = g.tracks[0].frames.iter().flat_map(|f| f.data.iter().copied()).collect();
    assert!(left == all[50_000..]);
}

/// Lo que retienen las muestras: la suma de lo reservado por los trozos distintos.
fn retained(store: &Store) -> usize {
    let g = lock(&store.st);
    let mut chunks: Vec<(*const Vec<u8>, usize)> =
        g.tracks.iter().flat_map(|t| &t.frames).map(|f| (Arc::as_ptr(&f.data.chunk), f.data.chunk.capacity())).collect();
    chunks.sort_unstable();
    chunks.dedup();
    chunks.iter().map(|c| c.1).sum()
}

/// Un renderer que deja casi todo lo que mando sin decir de que muestra es, y lo va diciendo de
/// byte en byte, no hace retener mas de lo que cuentan las muestras.
#[test]
fn what_is_left_unsaid_is_not_kept_by_the_samples() {
    let store = Store::default();
    store.apply(MseOp::Tracks { tracks: vec![quality(1, 320)] }).unwrap();
    let data = |n| MseOp::Data { track: 1, data: sillar_protocol::Bytes(vec![0; n]) };
    let frame = |p: i64, size: u32| MseFrame { pts: p, dts: p, duration: 1, size, key: true, discard: 0 };
    let one = |p| MseOp::Frames { track: 1, frames: vec![frame(p, 1)] };
    store.apply(data(1 << 20)).unwrap();
    store.apply(one(0)).unwrap();
    for p in 1..50 {
        store.apply(data(1)).unwrap();
        store.apply(one(p)).unwrap();
    }
    assert_eq!(lock(&store.st).bytes, 50);
    assert!(retained(&store) <= 100, "retenidos {}", retained(&store));
    // Y un mensaje con una muestra que no cabe no deja ninguna.
    let bad = MseOp::Frames { track: 1, frames: vec![frame(50, 1), frame(51, u32::MAX)] };
    assert_eq!(store.apply(bad), Err("muestra sin datos"));
    assert_eq!(lock(&store.st).tracks[0].frames.len(), 50);
}

/// Lo de una seccion se copia (quien la creo puede seguir escribiendo) y un valor o un tamano
/// que no corresponden no se leen.
#[test]
fn shared_data_is_copied_and_bad_sections_are_refused() {
    let memory = SharedMemory::create(8192).unwrap();
    memory.write(0, &[7; 8192]).unwrap();
    let share = || memory.share_with(sillar_sys::ipc::Peer::this_process(), SharedAccess::ReadOnly).unwrap().0;
    let op = |section, len| MseOp::Shared { track: 1, section, len };
    let Ok(MseOp::Data { track: 1, data }) = unshare(op(share(), 8000)) else { panic!("sin datos") };
    memory.write(0, &[9; 8192]).unwrap();
    assert!(data.0 == [7; 8000]);
    assert!(unshare(op(share(), 1 << 24)).is_err(), "menor de lo anunciado");
    for bad in [0, u64::MAX, 0x7fff_fff0] {
        assert!(unshare(op(bad, 16)).is_err(), "{bad:x}");
    }
    assert!(matches!(unshare(MseOp::End { ended: true }), Ok(MseOp::End { ended: true })));
}

/// Quien la creo escribe mientras se lee: sale lo que salga, pero entero, y despues no cambia.
#[test]
fn what_is_read_stops_changing() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let memory = SharedMemory::create(1 << 20).unwrap();
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            let mut v = 0u8;
            while !stop.load(Ordering::Relaxed) {
                v = v.wrapping_add(1);
                memory.write(0, &vec![v; 1 << 20]).unwrap();
            }
        });
        for _ in 0..20 {
            let section = memory.share_with(sillar_sys::ipc::Peer::this_process(), SharedAccess::ReadOnly).unwrap().0;
            let Ok(MseOp::Data { data, .. }) = unshare(MseOp::Shared { track: 1, section, len: 1 << 20 }) else { panic!("sin datos") };
            let first = data.0.clone();
            std::thread::yield_now();
            assert!(data.0.len() == 1 << 20 && data.0 == first);
        }
        stop.store(true, Ordering::Relaxed);
    });
}

/// YouTube anade por delante otra calidad con su segmento de inicializacion: lo ya anadido
/// sigue con su SPS/PPS y el decodificador cambia justo antes de la primera muestra nueva,
/// tambien al saltar de una calidad a otra.
#[test]
fn each_sample_keeps_the_configuration_it_was_added_with() {
    let store = Store::default();
    store.apply(MseOp::Tracks { tracks: vec![quality(1, 320)] }).unwrap();
    append(&store, 0..4, 0);
    store.apply(MseOp::Tracks { tracks: vec![quality(2, 640)] }).unwrap();
    append(&store, 4..8, 4);
    assert_eq!(store.video_config(1).unwrap().1, 320, "el decodificador abierto sigue con la primera");
    assert_eq!(delivered(&store), ["0k1", "1", "2", "3", "cambio 640", "4k2", "5", "6", "7"]);
    assert_eq!(store.video_config(1).unwrap().1, 640);
    store.seek(1);
    assert_eq!(delivered(&store), ["cambio 320", "0k1", "1", "2", "3", "cambio 640", "4k2", "5", "6", "7"], "salto atras, a la otra calidad");
    store.seek(5);
    assert_eq!(delivered(&store), ["4k2", "5", "6", "7"], "salto en la misma calidad: sin cambio");
    // Sin muestras de la primera calidad, su configuracion se olvida.
    store.apply(MseOp::Remove { track: 1, start: 0, end: 4 }).unwrap();
    assert_eq!(lock(&store.st).tracks[0].configs.len(), 1);
    // La misma configuracion otra vez no es un cambio.
    store.apply(MseOp::Tracks { tracks: vec![quality(2, 640)] }).unwrap();
    append(&store, 8..10, 8);
    assert_eq!(delivered(&store), ["8k2", "9"]);
}

/// VP9: las muestras van tal cual con su marca de clave, sin avcC; el tamano de la pista es la
/// configuracion del decodificador y uno imposible no se acepta.
#[test]
fn vp9_samples_pass_through() {
    let vp9 =
        |a, b| MseTrack { id: 1, video: true, codec: sillar_protocol::MSE_CODEC_VP9, a, b, config: sillar_protocol::Bytes(Vec::new()), par_h: 1, par_v: 1 };
    let store = Store::default();
    for (a, b) in [(0, 360), (640, 0), (sillar_media::vp9::MAX_SIDE + 1, 360)] {
        assert!(store.apply(MseOp::Tracks { tracks: vec![vp9(a, b)] }).is_err(), "{a}x{b}");
    }
    store.apply(MseOp::Tracks { tracks: vec![vp9(640, 360)] }).unwrap();
    // Mismos bytes que `append` (el sexto, 0x88 en la clave): aqui no se interpretan.
    append(&store, 0..3, 0);
    assert_eq!(store.vp9_config(1), Some((640, 360)));
    assert_eq!(store.video_config(1), None);
    assert_eq!(delivered(&store), ["0k136", "1", "2"]);
}

/// VP8, igual que VP9: las muestras tal cual con su marca de clave; el lado de su cabecera no
/// pasa de 14 bits.
#[test]
fn vp8_samples_pass_through() {
    let vp8 =
        |a, b| MseTrack { id: 1, video: true, codec: sillar_protocol::MSE_CODEC_VP8, a, b, config: sillar_protocol::Bytes(Vec::new()), par_h: 1, par_v: 1 };
    let store = Store::default();
    for (a, b) in [(0, 360), (640, 0), (1 << 14, 360)] {
        assert!(store.apply(MseOp::Tracks { tracks: vec![vp8(a, b)] }).is_err(), "{a}x{b}");
    }
    store.apply(MseOp::Tracks { tracks: vec![vp8(640, 360)] }).unwrap();
    append(&store, 0..3, 0);
    assert_eq!(store.vp8_config(1), Some((640, 360)));
    assert_eq!((store.vp9_config(1), store.video_config(1)), (None, None));
    assert_eq!(delivered(&store), ["0k136", "1", "2"]);
}

/// El tope del reloj es el final del tramo de imagen en el que esta: crece al anadir lo que
/// sigue (o lo que tapa un hueco), un hueco pequeno no lo corta y desaparece al terminar.
#[test]
fn the_video_limit_is_the_end_of_the_run_the_clock_is_in() {
    const FRAME: i64 = 333_333;
    let add = |store: &Store, frames: std::ops::Range<i64>| {
        let list: Vec<MseFrame> =
            frames.clone().map(|i| MseFrame { pts: i * FRAME, dts: i * FRAME, duration: FRAME, size: 6, key: i % 30 == 0, discard: 0 }).collect();
        let data: Vec<u8> = frames.flat_map(|i| if i % 30 == 0 { [0, 0, 0, 2, 0x65, 0x88] } else { [0, 0, 0, 2, 0x41, 0x9a] }).collect();
        store.apply(MseOp::Data { track: 1, data: sillar_protocol::Bytes(data) }).unwrap();
        store.apply(MseOp::Frames { track: 1, frames: list }).unwrap();
    };
    let store = Store::default();
    store.apply(MseOp::Tracks { tracks: vec![quality(1, 320)] }).unwrap();
    assert_eq!(store.video_limit(0), None, "sin imagen no hay tramo");
    add(&store, 0..60);
    assert_eq!(store.video_limit(0), Some(60 * FRAME));
    assert_eq!(store.video_limit(60 * FRAME), Some(60 * FRAME), "parado en el tope, sigue siendo el tope");
    // Lo de mas alla de un hueco de 2 s no cuenta hasta que se tapa el hueco.
    add(&store, 120..180);
    assert_eq!(store.video_limit(30 * FRAME), Some(60 * FRAME));
    assert_eq!(store.video_limit(90 * FRAME), None, "en el hueco no hay tope");
    add(&store, 60..120);
    assert_eq!(store.video_limit(30 * FRAME), Some(180 * FRAME));
    // Un hueco de menos de medio segundo (aqui, tres fotogramas) no corta el tramo.
    add(&store, 183..200);
    assert_eq!(store.video_limit(0), Some(200 * FRAME));
    store.apply(MseOp::End { ended: true }).unwrap();
    assert_eq!(store.video_limit(0), None, "terminado, no llegara mas: sin tope");
}

/// Opus tras un salto empieza 80 ms antes del punto pedido (sin cruzar un hueco ni el
/// principio), como Chrome; el video y el AAC, no. El `DiscardPadding` llega al paquete.
#[test]
fn opus_seeks_start_80_ms_early_and_keep_their_discard_padding() {
    const MS20: i64 = 200_000;
    let audio = |codec| MseTrack { id: 1, video: false, codec, a: 48000, b: 2, config: sillar_protocol::Bytes(Vec::new()), par_h: 1, par_v: 1 };
    let add = |store: &Store, frames: std::ops::Range<i64>| {
        let list: Vec<MseFrame> = frames
            .clone()
            .map(|i| MseFrame { pts: i * MS20, dts: i * MS20, duration: MS20, size: 1, key: true, discard: if i == 9 { 50_000 } else { 0 } })
            .collect();
        store.apply(MseOp::Data { track: 1, data: sillar_protocol::Bytes(vec![0xFC; frames.count()]) }).unwrap();
        store.apply(MseOp::Frames { track: 1, frames: list }).unwrap();
    };
    let first = |store: &Store| {
        let mut g = lock(&store.st);
        let t = g.tracks.iter_mut().find(|t| t.id == 1).unwrap();
        let mut out = Vec::new();
        while let Some(d) = next(t, false).unwrap() {
            if let Demuxed::Packet(p) = d {
                out.push((p.time / MS20, p.discard));
            }
        }
        out
    };
    let store = Store::default();
    store.apply(MseOp::Tracks { tracks: vec![audio(sillar_protocol::MSE_CODEC_OPUS)] }).unwrap();
    add(&store, 0..10);
    // 130 ms esta en la muestra 6 (120..140); 80 ms antes, 50 ms, en la 2.
    store.seek(1_300_000);
    assert_eq!(first(&store).first(), Some(&(2, 0)));
    store.seek(600_000);
    assert_eq!(first(&store).first(), Some(&(0, 0)), "no antes del principio");
    store.seek(1_000_000);
    assert_eq!(first(&store).last(), Some(&(9, 50_000)), "el relleno del final llega al decodificador");
    // Lo de antes de un hueco mayor que el margen no cuenta.
    add(&store, 40..50);
    store.seek(40 * MS20 + 300_000);
    assert_eq!(first(&store).first(), Some(&(40, 0)));
    // Un hueco pequeno dentro del margen se cruza: a 250 ms (en la 12), desde 170 ms (la 8).
    let store = Store::default();
    store.apply(MseOp::Tracks { tracks: vec![audio(sillar_protocol::MSE_CODEC_OPUS)] }).unwrap();
    add(&store, 0..10);
    add(&store, 11..20);
    store.seek(2_500_000);
    assert_eq!(first(&store).first(), Some(&(8, 0)), "cruza el hueco de 20 ms");
    // Un cambio de configuracion corta: a 130 ms (la 6, de la segunda), desde la 5.
    let store = Store::default();
    store.apply(MseOp::Tracks { tracks: vec![audio(sillar_protocol::MSE_CODEC_OPUS)] }).unwrap();
    add(&store, 0..5);
    let mono = MseTrack { b: 1, ..audio(sillar_protocol::MSE_CODEC_OPUS) };
    store.apply(MseOp::Tracks { tracks: vec![mono] }).unwrap();
    add(&store, 5..10);
    store.seek(1_300_000);
    assert_eq!(first(&store).first(), Some(&(5, 0)), "no cruza el cambio de configuracion");
    let store = Store::default();
    store.apply(MseOp::Tracks { tracks: vec![audio(sillar_protocol::MSE_CODEC_AAC)] }).unwrap();
    add(&store, 0..10);
    store.seek(1_300_000);
    assert_eq!(first(&store).first(), Some(&(6, 0)), "AAC, sin margen");
}

/// `hvcC` con VPS, SPS y PPS que llevan `tag`, NAL de 4 bytes.
fn hevc(tag: u8) -> MseTrack {
    let mut c = vec![1, 1, 0x60, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 93, 0xF0, 0, 0xFC, 0xFD, 0xF8, 0xF8, 0, 0, 0x0F, 3];
    for kind in [32u8, 33, 34] {
        c.extend_from_slice(&[0x80 | kind, 0, 1, 0, 3, kind << 1, 1, tag]);
    }
    MseTrack { id: 1, video: true, codec: sillar_protocol::MSE_CODEC_HEVC, a: 640, b: 360, config: sillar_protocol::Bytes(c), par_h: 1, par_v: 1 }
}

/// HEVC: sus VPS/SPS/PPS con codigos de inicio van al proceso de GPU y delante de cada
/// fotograma clave; nunca por software; y un salto no se salta muestras (lo de H.264 no vale).
#[test]
fn hevc_goes_to_the_gpu_with_its_parameter_sets() {
    let store = Store::default();
    store.apply(MseOp::Tracks { tracks: vec![hevc(7)] }).unwrap();
    let (is_hevc, w, h, header) = store.video_config(1).unwrap();
    assert_eq!((is_hevc, w, h), (true, 640, 360));
    assert_eq!(header, [0, 0, 0, 1, 64, 1, 7, 0, 0, 0, 1, 66, 1, 7, 0, 0, 0, 1, 68, 1, 7]);
    assert_eq!(store.video_decoder(1).err().map(|e| e.kind()), Some(io::ErrorKind::Unsupported));
    // IDR_W_RADL (19) y dos TRAIL_N cuyos bytes, leidos como H.264, serian cortes que no
    // son de referencia.
    let trail = [0, 0, 0, 4, 0x01, 0x88, 0x84, 0x21];
    assert!(disposable_h264(&trail, 4));
    let data = [&[0, 0, 0, 4, 19 << 1, 1, 0xAF, 0x01][..], &trail, &trail].concat();
    let frames = (0..3).map(|p| MseFrame { pts: p, dts: p, duration: 1, size: 8, key: p == 0, discard: 0 }).collect();
    store.apply(MseOp::Data { track: 1, data: sillar_protocol::Bytes(data) }).unwrap();
    store.apply(MseOp::Frames { track: 1, frames }).unwrap();
    store.seek(2);
    let mut g = lock(&store.st);
    let t = g.tracks.iter_mut().find(|t| t.id == 1).unwrap();
    let mut got = Vec::new();
    while let Some(Demuxed::Packet(p)) = next(t, false).unwrap() {
        got.push(p.to_vec().unwrap());
    }
    drop(g);
    assert_eq!(got.len(), 3, "sin saltarse muestras");
    assert_eq!(got[0], [&header[..], &[0, 0, 0, 1, 19 << 1, 1, 0xAF, 0x01]].concat());
    assert_eq!(got[1], [0, 0, 0, 1, 0x01, 0x88, 0x84, 0x21]);
    // Un hvcC roto, o HEVC en una pista de audio, deja el reproductor en error.
    let mut bad = hevc(1);
    bad.config.0.truncate(30);
    assert!(Store::default().apply(MseOp::Tracks { tracks: vec![bad] }).is_err());
    let mut audio = hevc(1);
    audio.video = false;
    assert!(Store::default().apply(MseOp::Tracks { tracks: vec![audio] }).is_err());
}

/// Las configuraciones guardadas estan acotadas: las que nadie usa se olvidan y una pagina
/// que deja muestras de demasiadas calidades a la vez se queda en error.
#[test]
fn stored_configurations_are_bounded() {
    let store = Store::default();
    store.apply(MseOp::Tracks { tracks: vec![quality(0, 320)] }).unwrap();
    for i in 0..200u32 {
        store.apply(MseOp::Tracks { tracks: vec![quality((i % 2) as u8 + 1, 320 + i)] }).unwrap();
    }
    assert!(lock(&store.st).tracks[0].configs.len() <= 2, "sin muestras, solo la actual y la del decodificador");
    let mut failed = false;
    for i in 0..MAX_CONFIGS as i64 + 4 {
        if store.apply(MseOp::Tracks { tracks: vec![quality(3, 1000 + i as u32)] }).is_err() {
            failed = true;
            break;
        }
        append(&store, i * 2..i * 2 + 2, i * 2);
    }
    assert!(failed && lock(&store.st).tracks[0].configs.len() <= MAX_CONFIGS + 1);
}

/// Como Chrome: un salto a un hueco espera a que se tape, el sonido para donde hay un hueco,
/// la imagen lo cruza, y datos que empiezan a un segundo o mas no son el principio.
#[test]
fn holes_are_waited_for_like_chrome() {
    const MS20: i64 = 200_000;
    let audio =
        MseTrack { id: 1, video: false, codec: sillar_protocol::MSE_CODEC_AAC, a: 48000, b: 2, config: sillar_protocol::Bytes(Vec::new()), par_h: 1, par_v: 1 };
    // Muestras de 20 ms; `every` marca las clave (la imagen, una de cada diez).
    let add = |store: &Store, frames: std::ops::Range<i64>, every: i64| {
        let list: Vec<MseFrame> =
            frames.clone().map(|i| MseFrame { pts: i * MS20, dts: i * MS20, duration: MS20, size: 6, key: i % every == 0, discard: 0 }).collect();
        let data: Vec<u8> = frames.flat_map(|i| if i % every == 0 { [0, 0, 0, 2, 0x65, 0x88] } else { [0, 0, 0, 2, 0x41, 0x9a] }).collect();
        store.apply(MseOp::Data { track: 1, data: sillar_protocol::Bytes(data) }).unwrap();
        store.apply(MseOp::Frames { track: 1, frames: list }).unwrap();
    };
    let read = |store: &Store| {
        let mut g = lock(&store.st);
        let t = g.tracks.iter_mut().find(|t| t.id == 1).unwrap();
        let mut out = Vec::new();
        while let Some(d) = next(t, false).unwrap() {
            if let Demuxed::Packet(p) = d {
                out.push(p.time / MS20);
            }
        }
        out.first().copied().zip(out.last().copied())
    };
    let new = |track: MseTrack| {
        let store = Store::default();
        store.apply(MseOp::Tracks { tracks: vec![track] }).unwrap();
        store
    };
    // El sonido se para en el hueco (de 200 ms) y sigue cuando se tapa.
    let store = new(audio.clone());
    add(&store, 0..10, 1);
    add(&store, 20..30, 1);
    assert_eq!(read(&store), Some((0, 9)));
    add(&store, 10..20, 1);
    assert_eq!(read(&store), Some((10, 29)));
    // Falta una sola muestra: no es un hueco.
    let store = new(audio.clone());
    add(&store, 0..10, 1);
    add(&store, 11..20, 1);
    assert_eq!(read(&store), Some((0, 19)));
    // La imagen lo cruza reproduciendo, pero no se salta a el.
    let store = new(quality(1, 320));
    add(&store, 0..10, 10);
    add(&store, 20..30, 10);
    assert_eq!(read(&store), Some((0, 29)));
    store.seek(15 * MS20);
    assert_eq!(read(&store), None, "en el hueco no hay datos");
    add(&store, 10..20, 10);
    assert_eq!(read(&store), Some((10, 29)));
    // Hasta dos muestras antes del tramo siguiente vale; mas, no.
    let store = new(audio.clone());
    add(&store, 0..10, 1);
    add(&store, 100..110, 1);
    store.seek(97 * MS20);
    assert_eq!(read(&store), None);
    store.seek(98 * MS20);
    assert_eq!(read(&store), Some((100, 109)));
    // Desde el principio: a menos de un segundo, si; a un segundo o mas, hay que ir alli.
    let store = new(audio.clone());
    add(&store, 45..55, 1);
    assert_eq!(read(&store), Some((45, 54)));
    store.seek(0);
    assert_eq!(read(&store), Some((45, 54)));
    let store = new(audio);
    add(&store, 100..110, 1);
    assert_eq!(read(&store), None);
    store.seek(0);
    assert_eq!(read(&store), None);
    store.seek(100 * MS20);
    assert_eq!(read(&store), Some((100, 109)));
}

/// Quitar va en orden de decodificacion, como en el renderer y en Chrome: desde el P que se
/// presenta despues se llevan tambien los B anteriores, hasta el siguiente fotograma clave.
#[test]
fn removing_takes_what_is_decoded_after_up_to_the_next_key() {
    let store = Store::default();
    store.apply(MseOp::Tracks { tracks: vec![quality(1, 320)] }).unwrap();
    // En orden de decodificacion: I0 P4 B2 b1 b3, y otro grupo I5 P6.
    let order = [0i64, 4, 2, 1, 3, 5, 6];
    let frames = order.iter().enumerate().map(|(d, &p)| MseFrame { pts: p, dts: d as i64, duration: 1, size: 6, key: p == 0 || p == 5, discard: 0 });
    let data = order.iter().flat_map(|&p| if p == 0 || p == 5 { [0, 0, 0, 2, 0x65, 0x88] } else { [0, 0, 0, 2, 0x41, 0x9a] }).collect();
    store.apply(MseOp::Data { track: 1, data: sillar_protocol::Bytes(data) }).unwrap();
    store.apply(MseOp::Frames { track: 1, frames: frames.collect() }).unwrap();
    store.apply(MseOp::Remove { track: 1, start: 3, end: 4 }).unwrap();
    let left: Vec<i64> = lock(&store.st).tracks[0].frames.iter().map(|f| f.pts).collect();
    assert_eq!(left, [0, 5, 6]);
}
