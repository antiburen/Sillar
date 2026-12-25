//! Entradas hostiles: datos al azar detras de cabeceras validas no dan panico, los tamanos se
//! comprueban antes de reservar y sin fotograma clave no hay nada que predecir.

#![forbid(unsafe_code)]

use rsm_vp8::{Decoder, Error, Picture, decode};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

/// Un fotograma clave de `w` x `h` con `body` detras; la primera particion dice medir `first`.
fn key_frame(w: u16, h: u16, first: usize, body: &[u8]) -> Vec<u8> {
    let tag = (first as u32) << 5 | 1 << 4;
    let mut d = vec![tag as u8, (tag >> 8) as u8, (tag >> 16) as u8, 0x9d, 0x01, 0x2a];
    d.extend(w.to_le_bytes());
    d.extend(h.to_le_bytes());
    d.extend_from_slice(body);
    d
}

/// Un fotograma inter de version `version`, a mostrar o no.
fn inter_frame(version: u8, show: bool, first: usize, body: &[u8]) -> Vec<u8> {
    let tag = 1 | u32::from(version) << 1 | u32::from(show) << 4 | (first as u32) << 5;
    let mut d = vec![tag as u8, (tag >> 8) as u8, (tag >> 16) as u8];
    d.extend_from_slice(body);
    d
}

#[test]
fn random_streams_do_not_panic() {
    let mut rng = Rng(0x5851_F42D_4C95_7F2D);
    let mut decoder = Decoder::new(1 << 20);
    let mut shown = 0;
    let mut size = (0, 0);
    for i in 0..4000 {
        let len = 8 + (rng.next() % 600) as usize;
        let body = rng.bytes(len);
        let first = (rng.next() as usize) % (len + 1);
        // Cada tantos, un fotograma clave que cambia de tamano con las referencias del anterior por medio.
        let key = i % 40 == 0 || size == (0, 0);
        let new_size = (1 + (rng.next() % 70) as u16, 1 + (rng.next() % 70) as u16);
        let packet = if key {
            key_frame(new_size.0, new_size.1, first, &body)
        } else {
            inter_frame((rng.next() % 8) as u8, !rng.next().is_multiple_of(4), first, &body)
        };
        if let Ok(Some(p)) = decoder.decode(&packet) {
            if key {
                size = new_size;
            }
            assert_eq!((p.width, p.height), (size.0 as usize, size.1 as usize));
            assert!(p.y().len() >= p.y_stride() * (p.height - 1) + p.width);
            shown += 1;
        }
    }
    assert!(shown > 100, "{shown}");
}

/// Las mismas tramas dan lo mismo en un decodificador nuevo: nada se lee de memoria reutilizada.
#[test]
fn output_does_not_depend_on_earlier_videos() {
    let mut rng = Rng(77);
    let key = loop {
        let body = rng.bytes(900);
        let packet = key_frame(48, 32, 400, &body);
        if Decoder::new(1 << 20).decode(&packet).is_ok() {
            break packet;
        }
    };
    let stream: Vec<Vec<u8>> = std::iter::once(key).chain((1..200).map(|_| inter_frame(0, true, 300, &rng.bytes(900)))).collect();
    let run = |decoder: &mut Decoder| {
        let mut out = Vec::new();
        for packet in &stream {
            if let Ok(Some(p)) = decoder.decode(packet) {
                out.push((0..p.height).flat_map(|y| p.y()[y * p.y_stride()..][..p.width].to_vec()).collect::<Vec<u8>>());
            }
        }
        out
    };
    let fresh = run(&mut Decoder::new(1 << 20));
    let mut used = Decoder::new(1 << 20);
    for _ in 0..50 {
        let body = rng.bytes(900);
        let _ = used.decode(&key_frame(48, 32, 400, &body));
    }
    used.reset();
    assert!(fresh.len() > 10, "{}", fresh.len());
    assert_eq!(run(&mut used), fresh);
}

#[test]
fn refuses_before_reserving() {
    let body = [0u8; 64];
    let huge = key_frame(16383, 16383, 32, &body);
    assert_eq!(Decoder::new(1 << 20).decode(&huge).err(), Some(Error::TooLarge));
    assert_eq!(decode(&huge, 1 << 20).err(), Some(Error::TooLarge));
    let inter = inter_frame(0, true, 8, &body);
    assert_eq!(Decoder::new(1 << 20).decode(&inter).err(), Some(Error::Corrupt("VP8 sin fotograma clave previo")));
    // Un tamano que la primera particion no puede llenar se rechaza antes de reservarlo.
    assert_eq!(Decoder::new(1 << 24).decode(&key_frame(4096, 4096, 64, &body)).err(), Some(Error::Truncated));
    // Particiones que se pasan del final.
    let mut decoder = Decoder::new(1 << 20);
    assert_eq!(decoder.decode(&key_frame(16, 16, 1000, &body)).err(), Some(Error::Truncated));
    for cut in 0..12 {
        assert!(decoder.decode(&key_frame(16, 16, 8, &body)[..cut.max(1)]).is_err());
    }
    // Un fotograma vacio no muestra nada.
    assert!(matches!(decoder.decode(&[]), Ok(None)));
}

/// Muchos alternativos ocultos seguidos: no se muestran y no se acumulan.
#[test]
fn hidden_frames_show_nothing() {
    let mut rng = Rng(5);
    let mut decoder = Decoder::new(1 << 20);
    let body = rng.bytes(600);
    assert!(decoder.decode(&key_frame(32, 32, 200, &body)).is_ok());
    for _ in 0..500 {
        let body = rng.bytes(300);
        assert!(!matches!(decoder.decode(&inter_frame(0, false, 100, &body)), Ok(Some(_))));
    }
}

/// Codificador aritmetico minimo (seccion 7 del RFC 6386) para escribir cabeceras con los campos que se quieran.
struct Writer {
    bits: Vec<u8>,
    low: u32,
    range: u32,
}

impl Writer {
    fn new() -> Writer {
        Writer { bits: Vec::new(), low: 0, range: 255 }
    }

    fn put(&mut self, bit: bool, prob: u32) {
        let split = 1 + (((self.range - 1) * prob) >> 8);
        if bit {
            self.low += split;
            self.range -= split;
        } else {
            self.range = split;
        }
        if self.low > 255 {
            self.low -= 256;
            for b in self.bits.iter_mut().rev() {
                *b ^= 1;
                if *b == 1 {
                    break;
                }
            }
        }
        while self.range < 128 {
            self.bits.push((self.low >> 7) as u8);
            self.low = (self.low << 1) & 255;
            self.range <<= 1;
        }
    }

    fn flag(&mut self, bit: bool) {
        self.put(bit, 128);
    }

    fn literal(&mut self, n: u32, v: u64) {
        for i in (0..n).rev() {
            self.flag(v >> i & 1 != 0);
        }
    }

    /// Lo que sigue a estos bytes se decodifica a partir de lo que se les anada.
    fn finish(mut self) -> Vec<u8> {
        self.bits.extend((0..8).rev().map(|i| (self.low >> i) as u8 & 1));
        self.bits.resize(self.bits.len().next_multiple_of(8), 0);
        self.bits.chunks(8).map(|c| c.iter().fold(0, |a, b| a << 1 | b)).collect()
    }
}

/// Lo que se ha escrito en la cabecera de un fotograma.
struct Written {
    version: u8,
    partitions: usize,
    keeps_probs: bool,
    packet: Vec<u8>,
}

/// Un fotograma de `size` (clave) o inter, con todos los campos de la cabecera al azar y modos y
/// coeficientes al azar detras.
fn written_frame(rng: &mut Rng, size: Option<(u16, u16)>) -> Written {
    let key = size.is_some();
    let mut w = Writer::new();
    let some = |rng: &mut Rng, one_in: u64| rng.next().is_multiple_of(one_in);
    if key {
        w.literal(2, rng.next() & 3);
    }
    let segmentation = some(rng, 2);
    w.flag(segmentation);
    if segmentation {
        let (map, data) = (some(rng, 2), some(rng, 2));
        w.flag(map);
        w.flag(data);
        if data {
            w.flag(some(rng, 2));
            for bits in [7, 6] {
                for _ in 0..4 {
                    let present = some(rng, 2);
                    w.flag(present);
                    if present {
                        w.literal(bits + 1, rng.next());
                    }
                }
            }
        }
        if map {
            for _ in 0..3 {
                let present = some(rng, 2);
                w.flag(present);
                if present {
                    w.literal(8, rng.next());
                }
            }
        }
    }
    w.flag(some(rng, 2));
    w.literal(6, rng.next());
    w.literal(3, rng.next());
    let deltas = some(rng, 2);
    w.flag(deltas);
    if deltas {
        let update = some(rng, 2);
        w.flag(update);
        if update {
            for _ in 0..8 {
                let present = some(rng, 2);
                w.flag(present);
                if present {
                    w.literal(7, rng.next());
                }
            }
        }
    }
    let log2 = rng.next() % 4;
    w.literal(2, log2);
    w.literal(7, rng.next());
    for _ in 0..5 {
        let present = some(rng, 3);
        w.flag(present);
        if present {
            w.literal(5, rng.next());
        }
    }
    if !key {
        let (golden, altref) = (some(rng, 3), some(rng, 3));
        w.flag(golden);
        w.flag(altref);
        if !golden {
            w.literal(2, rng.next() % 3);
        }
        if !altref {
            w.literal(2, rng.next() % 3);
        }
        w.flag(some(rng, 2));
        w.flag(some(rng, 2));
    }
    let keeps_probs = some(rng, 2);
    w.flag(keeps_probs);
    if !key {
        w.flag(some(rng, 2));
    }
    let mut first = w.finish();
    let extra = 40 + (rng.next() % 400) as usize;
    first.extend(rng.bytes(extra));
    let partitions = 1 << log2;
    let tokens: Vec<Vec<u8>> = (0..partitions)
        .map(|_| {
            let len = (rng.next() % 300) as usize;
            rng.bytes(len)
        })
        .collect();
    let mut body = first.clone();
    for t in &tokens[..partitions - 1] {
        body.extend_from_slice(&(t.len() as u32).to_le_bytes()[..3]);
    }
    body.extend(tokens.concat());
    let version = (rng.next() % 4) as u8;
    let packet = match size {
        Some((width, height)) => {
            let scale = (rng.next() & 3) as u16;
            let mut d = key_frame(width | scale << 14, height | scale << 14, first.len(), &body);
            d[0] |= version << 1;
            d
        }
        None => inter_frame(version, !some(rng, 5), first.len(), &body),
    };
    Written { version, partitions, keeps_probs, packet }
}

/// Bits cambiados, bytes pisados y cortes.
fn mutate(rng: &mut Rng, packet: &[u8]) -> Vec<u8> {
    let mut d = packet.to_vec();
    for _ in 0..1 + rng.next() % 8 {
        if d.is_empty() {
            break;
        }
        let at = (rng.next() % d.len() as u64) as usize;
        match rng.next() % 4 {
            0 => d[at] ^= 1 << (rng.next() % 8),
            1 => d[at] = rng.next() as u8,
            2 => d.truncate(at),
            _ => d[at..].iter_mut().take(3).for_each(|b| *b = 255),
        }
    }
    d
}

/// Un fotograma decodificado, fila a fila sin lo que sobra de cada una.
fn visible(p: &Picture) -> Vec<u8> {
    let (cw, ch) = (p.width.div_ceil(2), p.height.div_ceil(2));
    let mut out: Vec<u8> = (0..p.height).flat_map(|y| p.y()[y * p.y_stride()..][..p.width].to_vec()).collect();
    for plane in [p.u(), p.v()] {
        out.extend((0..ch).flat_map(|y| plane[y * p.uv_stride()..][..cw].to_vec()));
    }
    out
}

/// Flujos bien formados con todo lo que admite la cabecera (perfiles, particiones, segmentos,
/// copias entre referencias, probabilidades que no duran, escalado) con tramas mutadas por medio:
/// sin panico, y una trama rechazada no cambia nada de lo que sigue.
#[test]
fn mutated_streams_do_not_panic_or_leave_traces() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut seen = std::collections::BTreeSet::new();
    let (mut shown, mut refused) = (0, 0);
    for _ in 0..150 {
        let size = (1 + (rng.next() % 90) as u16, 1 + (rng.next() % 90) as u16);
        // `control` no recibe las tramas rechazadas.
        let mut decoder = Decoder::new(1 << 16);
        let mut control = Decoder::new(1 << 16);
        let check = |a: Option<Picture>, b: Option<Picture>| {
            assert_eq!(a.is_some(), b.is_some());
            if let (Some(a), Some(b)) = (&a, &b) {
                assert_eq!((a.width, a.height), (b.width, b.height));
                assert!(a.width * a.height <= 1 << 16);
                assert!(visible(a) == visible(b));
            }
            a.is_some()
        };
        for i in 0..24 {
            let frame = written_frame(&mut rng, (i % 12 == 0).then_some(size));
            let good = decoder.decode(&frame.packet);
            let same = control.decode(&frame.packet);
            assert_eq!(good.as_ref().err(), same.as_ref().err());
            if check(good.unwrap_or(None), same.unwrap_or(None)) {
                seen.insert((frame.version, frame.partitions, frame.keeps_probs));
                shown += 1;
            }
            let bad = mutate(&mut rng, &frame.packet);
            match decoder.decode(&bad) {
                Ok(a) => {
                    check(a, control.decode(&bad).expect("lo mismo en los dos"));
                }
                Err(_) => refused += 1,
            }
        }
    }
    assert!(shown > 2000, "{shown}");
    assert!(refused > 100, "{refused}");
    // Los cuatro perfiles con cada numero de particiones, con probabilidades que duran y que no.
    assert!(seen.len() > 24, "{}", seen.len());
}

/// Las versiones reservadas (4 a 7) predicen con seis coeficientes y color a fraccion de pixel, como la 0.
#[test]
fn reserved_versions_decode_like_version_0() {
    let mut rng = Rng(11);
    let (key, body) = loop {
        let body = rng.bytes(900);
        let packet = key_frame(64, 48, 400, &body);
        if Decoder::new(1 << 20).decode(&packet).is_ok() {
            break (packet, rng.bytes(900));
        }
    };
    let second = |version: u8| {
        let mut decoder = Decoder::new(1 << 20);
        decoder.decode(&key).unwrap();
        visible(&decoder.decode(&inter_frame(version, true, 300, &body)).unwrap().unwrap())
    };
    let six_tap = second(0);
    assert!(six_tap != second(1), "la trama de prueba no distingue los filtros");
    for version in 4..8 {
        assert!(second(version) == six_tap, "version {version}");
    }
}

/// Un fotograma clave con segmentacion, un cuantizador por segmento y, con `map`, el mapa.
fn segmented_key_frame(map: bool, body: &[u8]) -> Vec<u8> {
    let mut w = Writer::new();
    w.literal(2, 0);
    w.flag(true);
    w.flag(map);
    w.flag(true);
    // Valores absolutos: cuantizadores muy distintos y sin cambios de filtro.
    w.flag(true);
    for q in [4, 40, 80, 127] {
        w.flag(true);
        w.literal(8, q << 1);
    }
    for _ in 0..4 {
        w.flag(false);
    }
    if map {
        for _ in 0..3 {
            w.flag(true);
            w.literal(8, 128);
        }
    }
    // Tipo, nivel y nitidez del filtro, sin ajustes, una particion, qi sin correcciones y probabilidades que duran.
    w.flag(false);
    w.literal(6, 0);
    w.literal(3, 0);
    w.flag(false);
    w.literal(2, 0);
    w.literal(7, 20);
    for _ in 0..5 {
        w.flag(false);
    }
    w.flag(true);
    let mut first = w.finish();
    first.extend_from_slice(body);
    let mut d = key_frame(64, 64, first.len(), &first);
    d.extend_from_slice(body);
    d
}

/// Sin mapa nuevo, un fotograma clave no hereda los segmentos del anterior, como en libvpx.
#[test]
fn a_key_frame_without_a_segment_map_forgets_the_old_one() {
    let mut rng = Rng(13);
    let (with_map, without) = (segmented_key_frame(true, &rng.bytes(600)), segmented_key_frame(false, &rng.bytes(600)));
    let mut used = Decoder::new(1 << 20);
    used.decode(&with_map).unwrap();
    let after = visible(&used.decode(&without).unwrap().unwrap());
    let fresh = visible(&Decoder::new(1 << 20).decode(&without).unwrap().unwrap());
    assert!(after == fresh);
}
