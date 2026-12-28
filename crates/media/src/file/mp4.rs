//! MP4 sin fragmentar (ISO/IEC 14496-12): las pistas de `moov` con un indice de sus muestras hecho
//! al abrir. Video `vp09` (los demas se anuncian sin decodificador) y sonido AAC, MP3, Opus y FLAC.

use super::{Codec, Error, Kind, MAX_SAMPLE, Sample, Stream, read_some, read_vec, ticks};
use crate::mp4::{self, opus_head};
use crate::webm::Source;
use std::ops::Range;

/// `moov` mas grande.
const MAX_MOOV: u64 = 64 << 20;
/// Cajas de primer nivel que se recorren buscando `moov`.
const MAX_TOP: usize = 4096;
/// Pistas que se miran.
const MAX_TRACKS: usize = 16;
/// Muestras entre todas las pistas (unas diez horas de sonido).
const MAX_SAMPLES: usize = 1 << 21;
/// Lo que se retrocede en el sonido al saltar.
const PREROLL: i64 = 800_000;

#[derive(Clone, Copy)]
struct Entry {
    offset: u64,
    size: u32,
    duration: u32,
    /// En unidades de la pista.
    dts: i64,
    /// Lo que la presentacion va detras de la decodificacion.
    delay: i32,
    key: bool,
}

struct Track {
    scale: u32,
    /// Desplazamiento de la lista de edicion, en unidades de 100 ns.
    offset: i64,
    entries: Vec<Entry>,
    next: usize,
}

impl Track {
    fn dts(&self, e: &Entry) -> i64 {
        ticks(e.dts, self.scale).saturating_add(self.offset)
    }

    fn pts(&self, e: &Entry) -> i64 {
        ticks(e.dts.saturating_add(i64::from(e.delay)), self.scale).saturating_add(self.offset)
    }
}

pub(super) struct Mp4 {
    tracks: Vec<Track>,
}

/// Las cajas de `b[r]`: tipo y cuerpo.
fn boxes(b: &[u8], r: Range<usize>) -> impl Iterator<Item = ([u8; 4], Range<usize>)> + '_ {
    let mut at = r.start;
    std::iter::from_fn(move || {
        let h = b.get(at..at.checked_add(8)?).filter(|_| at + 8 <= r.end)?;
        let kind = [h[4], h[5], h[6], h[7]];
        let (head, size) = match u32::from_be_bytes([h[0], h[1], h[2], h[3]]) {
            1 => (16, be(b, at + 8, 8)?),
            0 => (8, (r.end - at) as u64),
            s => (8, u64::from(s)),
        };
        let end = usize::try_from(size).ok().and_then(|s| at.checked_add(s)).filter(|&e| e <= r.end && size >= head as u64)?;
        let body = at + head..end;
        at = end;
        Some((kind, body))
    })
}

fn find(b: &[u8], r: &Range<usize>, kind: &[u8; 4]) -> Option<Range<usize>> {
    boxes(b, r.clone()).find(|(k, _)| k == kind).map(|(_, r)| r)
}

fn path(b: &[u8], r: &Range<usize>, kinds: &[&[u8; 4]]) -> Option<Range<usize>> {
    kinds.iter().try_fold(r.clone(), |r, k| find(b, &r, k))
}

fn be(b: &[u8], at: usize, n: usize) -> Option<u64> {
    Some(b.get(at..at.checked_add(n)?)?.iter().fold(0u64, |a, &x| (a << 8) | u64::from(x)))
}

/// Una tabla de una caja completa: cuantas entradas declara y donde empiezan. Tienen que caber.
fn table(b: &[u8], r: &Range<usize>, header: usize, width: usize) -> Option<(usize, usize)> {
    let count = usize::try_from(be(b, r.start + header - 4, 4)?).ok()?;
    let at = r.start + header;
    (count.checked_mul(width)? <= r.end.checked_sub(at)?).then_some((at, count))
}

/// La caja `moov` entera, buscada entre las de primer nivel.
fn read_moov(src: &dyn Source) -> Result<Vec<u8>, Error> {
    let mut pos = 0u64;
    for _ in 0..MAX_TOP {
        let mut h = [0u8; 16];
        let n = read_some(src, pos, &mut h)?;
        if n < 8 {
            break;
        }
        let (head, size) = match u32::from_be_bytes([h[0], h[1], h[2], h[3]]) {
            1 if n == 16 => (16, u64::from_be_bytes([h[8], h[9], h[10], h[11], h[12], h[13], h[14], h[15]])),
            0 => (8, src.len().map_or(0, |l| l.saturating_sub(pos))),
            s => (8, u64::from(s)),
        };
        if size < head {
            return Err(Error::Invalid("caja de MP4"));
        }
        match &h[4..8] {
            b"moov" => {
                if size - head > MAX_MOOV {
                    return Err(Error::Unsupported("moov demasiado grande"));
                }
                return read_vec(src, pos + head, (size - head) as usize);
            }
            b"moof" => return Err(Error::Unsupported("MP4 fragmentado")),
            _ => {}
        }
        pos = pos.checked_add(size).ok_or(Error::Invalid("caja de MP4"))?;
    }
    Err(Error::Invalid("MP4 sin moov"))
}

/// Las muestras de una pista segun su `stbl`. `room`: cuantas caben aun.
fn index(b: &[u8], stbl: &Range<usize>, room: usize) -> Option<Vec<Entry>> {
    let empty = Entry { offset: 0, size: 0, duration: 0, dts: 0, delay: 0, key: true };
    // Tamanos: fijo o en tabla.
    let mut entries = if let Some(r) = find(b, stbl, b"stsz") {
        let fixed = u32::try_from(be(b, r.start + 4, 4)?).ok()?;
        let count = usize::try_from(be(b, r.start + 8, 4)?).ok().filter(|&n| n <= room)?;
        let mut v = vec![Entry { size: fixed, ..empty }; count];
        if fixed == 0 {
            let (at, _) = table(b, &r, 12, 4)?;
            for (i, e) in v.iter_mut().enumerate() {
                e.size = be(b, at + 4 * i, 4)? as u32;
            }
        }
        v
    } else {
        let r = find(b, stbl, b"stz2")?;
        let bits = *b.get(r.start + 7)?;
        let count = usize::try_from(be(b, r.start + 8, 4)?).ok().filter(|&n| n <= room)?;
        let mut v = vec![empty; count];
        for (i, e) in v.iter_mut().enumerate() {
            let at = r.start + 12;
            e.size = match bits {
                4 => u32::from(if i % 2 == 0 { b.get(at + i / 2)? >> 4 } else { b.get(at + i / 2)? & 15 }),
                8 => be(b, at + i, 1)? as u32,
                16 => be(b, at + 2 * i, 2)? as u32,
                _ => return None,
            };
            if at + (i * usize::from(bits)) / 8 >= r.end {
                return None;
            }
        }
        v
    };
    let count = entries.len();

    let stts = find(b, stbl, b"stts")?;
    let (at, runs) = table(b, &stts, 8, 8)?;
    let (mut i, mut dts) = (0, 0i64);
    for r in 0..runs {
        let n = usize::try_from(be(b, at + 8 * r, 4)?).ok()?;
        let delta = be(b, at + 8 * r + 4, 4)? as u32;
        for e in entries.iter_mut().skip(i).take(n) {
            (e.dts, e.duration) = (dts, delta);
            dts = dts.saturating_add(i64::from(delta));
        }
        i = i.saturating_add(n).min(count);
    }
    // Sin instante no se pueden dar.
    entries.truncate(i);
    let count = entries.len();

    if let Some(ctts) = find(b, stbl, b"ctts") {
        let (at, runs) = table(b, &ctts, 8, 8)?;
        let mut i = 0;
        for r in 0..runs {
            let n = usize::try_from(be(b, at + 8 * r, 4)?).ok()?;
            // Con signo tambien en la version 0, como lo leen todos.
            let delay = be(b, at + 8 * r + 4, 4)? as u32 as i32;
            entries.iter_mut().skip(i).take(n).for_each(|e| e.delay = delay);
            i = i.saturating_add(n).min(count);
        }
    }
    if let Some(stss) = find(b, stbl, b"stss") {
        let (at, n) = table(b, &stss, 8, 4)?;
        entries.iter_mut().for_each(|e| e.key = false);
        for k in 0..n {
            let number = usize::try_from(be(b, at + 4 * k, 4)?).ok()?;
            if let Some(e) = number.checked_sub(1).and_then(|i| entries.get_mut(i)) {
                e.key = true;
            }
        }
    }

    // Posiciones: los bloques y cuantas muestras lleva cada uno.
    let (chunks, width) = match find(b, stbl, b"stco") {
        Some(r) => (r, 4),
        None => (find(b, stbl, b"co64")?, 8),
    };
    let (chunk_at, chunk_count) = table(b, &chunks, 8, width)?;
    let stsc = find(b, stbl, b"stsc")?;
    let (run_at, run_count) = table(b, &stsc, 8, 12)?;
    let (mut sample, mut run, mut per) = (0, 0, 0usize);
    for chunk in 0..chunk_count {
        while run < run_count && be(b, run_at + 12 * run, 4)? <= chunk as u64 + 1 {
            per = usize::try_from(be(b, run_at + 12 * run + 4, 4)?).ok()?;
            run += 1;
        }
        let mut offset = be(b, chunk_at + width * chunk, width)?;
        for e in entries.iter_mut().skip(sample).take(per) {
            e.offset = offset;
            offset = offset.saturating_add(u64::from(e.size));
        }
        sample = sample.saturating_add(per).min(count);
        if sample == count {
            break;
        }
    }
    entries.truncate(sample);
    // Se reservo lo que `stsz` dice: solo se guarda lo que las demas tablas confirman.
    entries.shrink_to_fit();
    Some(entries)
}

/// Codec, tamano y formato de la primera descripcion de `stsd`.
fn describe(b: &[u8], stsd: &Range<usize>, kind: Kind) -> Option<Stream> {
    let (name, r) = boxes(b, stsd.start.checked_add(8)?..stsd.end).next()?;
    let mut s = Stream::new(kind, Codec::Unknown);
    match kind {
        Kind::Video => {
            s.width = be(b, r.start + 24, 2)? as u32;
            s.height = be(b, r.start + 26, 2)? as u32;
            s.codec = match &name {
                b"vp09" => Codec::Vp9,
                b"vp08" => Codec::Vp8,
                b"av01" => Codec::Av1,
                b"avc1" | b"avc3" => Codec::H264,
                _ => Codec::Unknown,
            };
            let children = r.start.checked_add(78)?..r.end;
            if let Some(p) = (children.start <= children.end).then(|| find(b, &children, b"pasp")).flatten() {
                let (h, v) = (be(b, p.start, 4)? as u32, be(b, p.start + 4, 4)? as u32);
                if h > 0 && v > 0 {
                    s.par = (h, v);
                }
            }
        }
        Kind::Audio => {
            let version = be(b, r.start + 8, 2)?;
            s.channels = be(b, r.start + 16, 2)? as u32;
            s.sample_rate = be(b, r.start + 24, 2)? as u32;
            let skip = match version {
                1 => 28 + 16,
                2 => 28 + 36,
                _ => 28,
            };
            let children = r.start.checked_add(skip).filter(|&c| c <= r.end)?..r.end;
            // QuickTime mete `esds` dentro de `wave`.
            let inside = |k: &[u8; 4]| find(b, &children, k).or_else(|| path(b, &children, &[b"wave", k]));
            match &name {
                b"mp4a" => match inside(b"esds").and_then(|e| mp4::esds_codec(&b[e])) {
                    Some(mp4::Codec::Aac(config)) => (s.codec, s.config) = (Codec::Aac, config),
                    Some(mp4::Codec::Mp3) => s.codec = Codec::Mp3,
                    _ => {}
                },
                b".mp3" => s.codec = Codec::Mp3,
                b"Opus" => {
                    let head = opus_head(&b[inside(b"dOps")?])?;
                    s.channels = u32::from(head[9]);
                    (s.codec, s.sample_rate, s.config) = (Codec::Opus, 48_000, head);
                }
                b"fLaC" => {
                    // Caja completa con los bloques de metadatos: el primero es `STREAMINFO`.
                    let d = inside(b"dfLa")?;
                    let info = b.get(d.start + 8..d.start + 42).filter(|_| d.start + 42 <= d.end)?;
                    (s.codec, s.config) = (Codec::Flac, info.to_vec());
                }
                _ => {}
            }
        }
        Kind::Other => {}
    }
    Some(s)
}

/// Lo que la lista de edicion desplaza: las ediciones vacias de delante retrasan y el comienzo de
/// la primera con contenido adelanta (el arranque del codificador queda antes de cero).
fn edit_offset(b: &[u8], trak: &Range<usize>, movie_scale: u32, scale: u32, trim: bool) -> i64 {
    let read = || -> Option<i64> {
        let r = path(b, trak, &[b"edts", b"elst"])?;
        let w = if *b.get(r.start)? == 1 { 8 } else { 4 };
        let count = be(b, r.start + 4, 4)?;
        let mut at = r.start + 8;
        let mut empty = 0i64;
        for _ in 0..count.min(64) {
            let duration = be(b, at, w)?;
            let raw = be(b, at + w, w)?;
            let start = if w == 8 { raw as i64 } else { i64::from(raw as u32 as i32) };
            at += 2 * w + 4;
            if start == -1 {
                empty = empty.saturating_add(i64::try_from(duration).unwrap_or(0));
                continue;
            }
            let start = if trim { ticks(start.max(0), scale) } else { 0 };
            return Some(ticks(empty, movie_scale).saturating_sub(start));
        }
        Some(ticks(empty, movie_scale))
    };
    read().unwrap_or(0)
}

/// `timescale` y duracion de un `mvhd` o `mdhd`.
fn scale_and_duration(b: &[u8], r: &Range<usize>) -> Option<(u32, u64)> {
    let (at, w) = if *b.get(r.start)? == 1 { (r.start + 20, 8) } else { (r.start + 12, 4) };
    let scale = be(b, at, 4)? as u32;
    let duration = be(b, at + 4, w)?;
    let unknown = if w == 8 { u64::MAX } else { u64::from(u32::MAX) };
    (scale > 0).then_some((scale, if duration == unknown { 0 } else { duration }))
}

pub(super) fn open(src: &dyn Source) -> Result<(Vec<Stream>, Option<i64>, Mp4), Error> {
    let moov = read_moov(src)?;
    let all = 0..moov.len();
    if find(&moov, &all, b"mvex").is_some() {
        return Err(Error::Unsupported("MP4 fragmentado"));
    }
    let (movie_scale, movie_duration) = find(&moov, &all, b"mvhd").and_then(|r| scale_and_duration(&moov, &r)).ok_or(Error::Invalid("MP4 sin mvhd"))?;
    let mut streams = Vec::new();
    let mut tracks = Vec::new();
    let mut room = MAX_SAMPLES;
    for (kind, trak) in boxes(&moov, all).filter(|(k, _)| k == b"trak").take(MAX_TRACKS) {
        debug_assert_eq!(&kind, b"trak");
        let track = || -> Option<(Stream, u32, Vec<Entry>)> {
            let mdia = find(&moov, &trak, b"mdia")?;
            let (scale, _) = scale_and_duration(&moov, &find(&moov, &mdia, b"mdhd")?)?;
            let hdlr = find(&moov, &mdia, b"hdlr")?;
            let kind = match moov.get(hdlr.start + 8..hdlr.start + 12)? {
                b"vide" => Kind::Video,
                b"soun" => Kind::Audio,
                _ => return None,
            };
            let stbl = path(&moov, &mdia, &[b"minf", b"stbl"])?;
            let stream = describe(&moov, &find(&moov, &stbl, b"stsd")?, kind)?;
            Some((stream, scale, index(&moov, &stbl, room)?))
        };
        let Some((stream, scale, entries)) = track() else { continue };
        room -= entries.len();
        // Opus ya descarta su arranque (`pre_skip`): no se recorta dos veces.
        let offset = edit_offset(&moov, &trak, movie_scale, scale, stream.codec != Codec::Opus);
        streams.push(stream);
        tracks.push(Track { scale, offset, entries, next: 0 });
    }
    if streams.is_empty() {
        return Err(Error::Invalid("MP4 sin pistas"));
    }
    let duration = (movie_duration > 0).then(|| ticks(i64::try_from(movie_duration).unwrap_or(i64::MAX), movie_scale));
    Ok((streams, duration, Mp4 { tracks }))
}

impl Mp4 {
    /// Entradas de indice con sitio reservado (pruebas).
    #[cfg(test)]
    pub(super) fn reserved(&self) -> usize {
        self.tracks.iter().map(|t| t.entries.capacity()).sum()
    }

    pub(super) fn read(&mut self, src: &dyn Source, selected: &[bool]) -> Result<Option<Sample>, Error> {
        let first = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(i, t)| selected[*i] && t.next < t.entries.len())
            .min_by_key(|(_, t)| t.dts(&t.entries[t.next]))
            .map(|(i, _)| i);
        let Some(stream) = first else { return Ok(None) };
        let t = &mut self.tracks[stream];
        let e = t.entries[t.next];
        t.next += 1;
        if u64::from(e.size) > MAX_SAMPLE {
            return Err(Error::Invalid("muestra demasiado grande"));
        }
        let mut data = vec![0; e.size as usize];
        // Un archivo cortado a medias se reproduce hasta donde llega.
        if read_some(src, e.offset, &mut data)? < data.len() {
            t.next = t.entries.len();
            return self.read(src, selected);
        }
        let t = &self.tracks[stream];
        let time = t.pts(&e);
        Ok(Some(Sample { stream, time, duration: ticks(i64::from(e.duration), t.scale), keyframe: e.key, discard: 0, data }))
    }

    pub(super) fn seek(&mut self, time: i64) {
        for t in &mut self.tracks {
            // Con fotogramas clave sueltos (video), el ultimo que se ve antes; si no (sonido),
            // la muestra de un poco antes.
            let sparse = t.entries.iter().any(|e| !e.key);
            let target = if sparse { time } else { time.saturating_sub(PREROLL) };
            let next = if sparse {
                t.entries.iter().rposition(|e| e.key && t.pts(e) <= target)
            } else {
                t.entries.partition_point(|e| t.pts(e) <= target).checked_sub(1)
            };
            t.next = next.unwrap_or(0);
        }
    }
}
