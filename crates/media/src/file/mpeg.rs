//! MP3 y AAC en ADTS sueltos, leidos segun hacen falta con [`crate::mpeg::Stream`]. La duracion
//! sale de la cabecera Xing/VBRI o, si no la hay, del tamano medio de las tramas del principio; los
//! saltos, de las posiciones ya recorridas y, mas alla, del ritmo medio.

use super::{Codec, Error, Kind, Sample, Stream, read_some, ticks};
use crate::mpeg::{self, Item};
use crate::webm::Source;
use crate::{TICKS, adts, mp3};

/// Lo que se lee de una vez.
const CHUNK: usize = 16 << 10;
/// Lo que se mira al abrir (tras las etiquetas).
const PROBE: usize = 64 << 10;
/// Posiciones que se recuerdan (una por segundo).
const MAX_INDEX: usize = 1 << 16;
/// Lo que se retrocede al saltar: la reserva de bits de capa III y el solape de AAC.
const PREROLL: i64 = 1_000_000;

pub(super) struct Mpeg {
    stream: mpeg::Stream,
    /// Donde empieza el sonido (tras las etiquetas) y hasta donde se ha leido.
    start: u64,
    at: u64,
    rate: u32,
    channels: u32,
    /// Muestras por canal dadas o saltadas hasta aqui.
    samples: u64,
    /// Las tramas de ahora son de otro formato: cuentan en el tiempo pero no salen.
    foreign: bool,
    /// (posicion de una trama, muestras anteriores a ella), de menor a mayor.
    index: Vec<(u64, u64)>,
    /// Bytes por muestra, segun el principio.
    bytes_per_sample: f64,
}

pub(super) fn open(src: &dyn Source, is_adts: bool) -> Result<(Vec<Stream>, Option<i64>, Mpeg), Error> {
    let mut head = [0u8; 10];
    let n = read_some(src, 0, &mut head)?;
    let start = if head[..n].starts_with(b"ID3") && n == 10 { adts::id3_len(&head) as u64 } else { 0 };
    let kind = if is_adts { mpeg::Kind::Adts } else { mpeg::Kind::Mp3 };
    let mut probe = vec![0; PROBE];
    let n = read_some(src, start, &mut probe)?;
    probe.truncate(n);
    let mut stream = mpeg::Stream::new(kind);
    stream.push(&probe);
    let mut format = None;
    let (mut frames, mut samples, mut per_frame) = (0u64, 0u64, 0u32);
    while let Some(item) = stream.next() {
        match item {
            Item::Format { rate, channels, config } => {
                format.get_or_insert((rate, channels, config));
            }
            Item::Frame { samples: s, .. } => {
                frames += 1;
                samples += u64::from(s);
                per_frame = s;
            }
        }
    }
    let Some((rate, channels, config)) = format.filter(|f| f.0 > 0 && frames > 0) else {
        return Err(Error::Invalid(if is_adts { "no es AAC en ADTS" } else { "no es MP3" }));
    };
    let bytes_per_sample = (probe.len() - stream.buffered()) as f64 / samples as f64;
    // La cabecera de un archivo de ritmo variable va en la primera trama.
    let declared = (!is_adts)
        .then(|| {
            let first = (0..probe.len()).find_map(|i| {
                let h = mp3::header(&probe[i..]).filter(|h| h.layer == 3)?;
                probe.get(i + h.len..).filter(|next| next.is_empty() || mp3::header(next).is_some()).map(|_| (i, h))
            })?;
            let (at, h) = first;
            mp3::declared_frames(&probe[at..(at + h.len).min(probe.len())], &h)
        })
        .flatten();
    let total = match declared {
        Some(n) => Some(u64::from(n) * u64::from(per_frame)),
        None => src.len().map(|l| (l.saturating_sub(start) as f64 / bytes_per_sample) as u64),
    };
    let duration = total.map(|t| ticks(i64::try_from(t).unwrap_or(i64::MAX), rate));
    let mut s = Stream::new(Kind::Audio, if is_adts { Codec::Aac } else { Codec::Mp3 });
    (s.sample_rate, s.channels, s.config) = (rate, channels, config);
    let d = Mpeg { stream: mpeg::Stream::new(kind), start, at: start, rate, channels, samples: 0, foreign: false, index: vec![(start, 0)], bytes_per_sample };
    Ok((vec![s], duration, d))
}

impl Mpeg {
    /// La siguiente trama, con las muestras que lleva; `None` al final.
    fn frame(&mut self, src: &dyn Source) -> Result<Option<(Vec<u8>, u32)>, Error> {
        loop {
            match self.stream.next() {
                Some(Item::Format { rate, channels, .. }) => self.foreign = (rate, channels) != (self.rate, self.channels),
                Some(Item::Frame { data, samples }) => return Ok(Some((data, samples))),
                None => {
                    let mut chunk = [0; CHUNK];
                    let n = read_some(src, self.at, &mut chunk)?;
                    if n == 0 {
                        return Ok(None);
                    }
                    self.at += n as u64;
                    self.stream.push(&chunk[..n]);
                }
            }
        }
    }

    /// Cuenta una trama ya sacada y recuerda donde empieza la siguiente.
    fn advance(&mut self, samples: u32) {
        self.samples = self.samples.saturating_add(u64::from(samples));
        let next = self.at - self.stream.buffered() as u64;
        if self.index.len() < MAX_INDEX && self.index.last().is_some_and(|l| self.samples >= l.1 + u64::from(self.rate) && next > l.0) {
            self.index.push((next, self.samples));
        }
    }

    pub(super) fn read(&mut self, src: &dyn Source) -> Result<Option<Sample>, Error> {
        loop {
            let Some((data, samples)) = self.frame(src)? else { return Ok(None) };
            let before = self.samples;
            self.advance(samples);
            if self.foreign {
                continue;
            }
            let time = ticks(i64::try_from(before).unwrap_or(i64::MAX), self.rate);
            let duration = ticks(i64::from(samples), self.rate);
            return Ok(Some(Sample { stream: 0, time, duration, keyframe: true, discard: 0, data }));
        }
    }

    pub(super) fn seek(&mut self, src: &dyn Source, time: i64) -> Result<(), Error> {
        let per = |t: i64| (i128::from(t.max(0)) * i128::from(self.rate) / i128::from(TICKS)) as u64;
        let target = per(time.saturating_sub(PREROLL));
        let i = self.index.partition_point(|p| p.1 <= target).saturating_sub(1);
        let (mut pos, mut samples) = self.index.get(i).copied().unwrap_or((self.start, 0));
        // Mas alla de lo recorrido: a ojo por el ritmo medio.
        if i + 1 == self.index.len() && target > samples.saturating_add(u64::from(self.rate) * 2) {
            let guess = pos.saturating_add(((target - samples) as f64 * self.bytes_per_sample) as u64);
            pos = src.len().map_or(guess, |l| guess.min(l));
            samples = target;
        }
        self.stream.jump();
        (self.at, self.samples, self.foreign) = (pos, samples, false);
        // Se adelanta hasta la trama del destino.
        while self.samples < target {
            let Some((_, n)) = self.frame(src)? else { break };
            self.advance(n);
        }
        Ok(())
    }
}
